//! Which projects a search by name finds, and how it reads on.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::*;
use serde_json::json;
use sqlx::PgPool;
use ws_core::ReadableByAll;
use ws_projects::Projects;

/// A site with a project for each of `names`, all of one owner. Each went
/// public a day after the one before it.
async fn public(pool: PgPool, names: &[&str]) -> Site {
    let site = Site::with_state(pool, Projects::new(), |state| {
        state.with_reading_access(ReadableByAll)
    });
    let site = site.await;
    let owner = site.person(1).await;
    for (key, name) in (0..).zip(names) {
        let made = site.create(owner, name, "Photos.", key).await;
        made.assert_status(StatusCode::CREATED);
        sqlx::query("UPDATE projects.projects SET public_at = to_timestamp($1) WHERE name = $2")
            .bind(f64::from(key) * 86_400.0)
            .bind(*name)
            .execute(&site.pool)
            .await
            .unwrap();
    }
    site
}

/// What a search answers a reader with a pass.
async fn search(site: &Site, query: &str) -> Reply {
    let request = Request::get(format!("/projects/search?{query}"))
        .header(ws_core::READING_PASS_HEADER, "any")
        .body(Body::empty());
    site.send(request.unwrap()).await
}

#[sqlx::test]
async fn only_a_project_that_everyone_signed_in_reads_is_found(pool: PgPool) {
    let site = public(pool, &["Alpha"]).await;
    let mut found = Vec::new();
    for state in [
        "public_at = NULL",
        "public_at = now() + interval '1 day'",
        "public_at = now()",
        "removed_by = ARRAY['\\x01'::bytea]",
        "removed_by = '{}', archived_at = now()",
    ] {
        let sql = sqlx::AssertSqlSafe(format!("UPDATE projects.projects SET {state}"));
        sqlx::query(sql).execute(&site.pool).await.unwrap();
        let reply = search(&site, "q=alpha").await;
        let page = reply.assert_status(StatusCode::OK);
        found.push(page["projects"].as_array().unwrap().len());
    }
    assert_eq!(found, [0, 0, 1, 0, 1]);
    let visitor = Request::get("/projects/search?q=alpha").body(Body::empty());
    let visitor = site.send(visitor.unwrap()).await;
    visitor.assert_refused(StatusCode::UNAUTHORIZED, "sign_in_required");
}

#[sqlx::test]
async fn a_search_takes_any_text_and_reads_on_in_the_order_it_names(pool: PgPool) {
    let names = ["Moss.North", "Mossy <Würth>", "Alpha a b c d e f g"];
    let site = public(pool, &names).await;
    let long = format!("q=moss%20{}", "x".repeat(200));
    for (query, found) in [
        ("q=NOR%20mos", vec![names[0]]),
        ("q=w%C3%9C", vec![names[1]]),
        ("q=moss'%20%7C%20w%C3%BC:*", vec![names[1]]),
        ("q=moss", vec![names[1], names[0]]),
        ("q=moss&sort=newest", vec![names[1], names[0]]),
        ("q=moss&sort=oldest", vec![names[0], names[1]]),
        // A letter alone is a word and not the start of one.
        ("q=m", vec![]),
        ("q=B", vec![names[2]]),
        // The ninth word does not count.
        ("q=alpha%20a%20b%20c%20d%20e%20f%20g%20moss", vec![names[2]]),
        (&long, vec![]),
        ("q=", vec![]),
        ("q=%00%5C'%26!(", vec![]),
    ] {
        let reply = search(&site, query).await;
        reply.assert_status(StatusCode::OK);
        assert_eq!(reply.column("projects", "name"), found, "{query}");
    }
    let alpha = search(&site, "q=alpha").await;
    assert_eq!(alpha.body["projects"][0]["description"], json!("Photos."));

    for sort in ["newest", "oldest"] {
        let all = search(&site, &format!("q=moss&sort={sort}")).await;
        let page = format!("q=moss&sort={sort}&limit=1");
        let first = search(&site, &page).await;
        let cursor = first.body["next_cursor"].as_str().unwrap();
        let second = search(&site, &format!("{page}&cursor={cursor}")).await;
        let mut read = first.column("projects", "name");
        read.extend(second.column("projects", "name"));
        assert_eq!(read, all.column("projects", "name"));
        assert!(second.body["next_cursor"].is_null());
        let other = if sort == "newest" { "oldest" } else { "newest" };
        let refused = search(&site, &format!("q=moss&sort={other}&cursor={cursor}")).await;
        refused.assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor");
    }
    for query in [
        "limit=1",
        "q=%FF",
        "q=moss&sort=handle",
        "q=moss&order=newest",
    ] {
        let refused = search(&site, query).await;
        refused.assert_refused(StatusCode::BAD_REQUEST, "malformed");
    }
}
