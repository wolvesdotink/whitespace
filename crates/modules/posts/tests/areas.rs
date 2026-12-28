//! The place a post is about: who says it, who finds the post by it.

use crate::common;

use axum::body::Body;
use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use ws_core::{AppState, LookupError, LookupFuture, ReadingAccess, ReadingPass};
use ws_protocol::AccountId;

async fn published(site: &Site, creator: &Creator, text: &str) -> String {
    let envelope = creator.post(text);
    let id = post_id(&envelope);
    let body = json!({ "post": b64(&envelope) }).to_string();
    let put = site.put_raw(creator.account, &id, body.into_bytes()).await;
    put.assert_status(StatusCode::CREATED);
    id
}

async fn say(site: &Site, creator: &Creator, post: &str, area: Value) -> Reply {
    let body = Body::from(json!({ "area": area }).to_string());
    let path = format!("/posts/{post}/area");
    site.send(request("PUT", &path, Some(creator.account), body))
        .await
}

async fn about(site: &Site, area: &str, query: &str) -> Reply {
    let path = with_query(&format!("/posts/by-area/{area}"), query);
    site.call("GET", &path, None).await
}

#[sqlx::test(migrations = false)]
async fn only_the_author_says_the_place_and_the_hub_keeps_no_earlier_one(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    let stranger = site.creator(account(2), 2).await;
    let older = published(&site, &quill, "First").await;
    let newer = published(&site, &quill, "Second").await;
    let record = site.read(&older).await;
    assert_eq!(record.body.get("area"), None);

    let refused = say(&site, &stranger, &older, json!("q2079")).await;
    refused.assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    for area in ["q1731", "q2079"] {
        let said = say(&site, &quill, &older, json!(area)).await;
        said.assert_status(StatusCode::NO_CONTENT);
    }
    let read = site.read(&older).await;
    let leipzig = json!({"id": "q2079", "within": "de-sn",
                         "name": {"en": "Leipzig", "de": "Leipzig"}});
    assert_eq!(read.body["area"], leipzig);
    assert_eq!(read.body["publication"], record.body["publication"]);
    let both = [newer, older.clone()];
    assert_eq!(site.account_page(quill.account, "").await.post_ids(), both);
    assert!(about(&site, "q1731", "").await.post_ids().is_empty());
    let exported = site.export(quill.account).await;
    assert_eq!(exported[0]["data"]["area"], leipzig);
    // Dresden, which the author said first, is nowhere, a stored request included.
    let earlier = "SELECT count(*) FROM posts.posts p
                   WHERE p::text LIKE '%q1731%' OR p::text LIKE '%7131373331%'";
    let earlier: i64 = sqlx::query_scalar(earlier)
        .fetch_one(&pool)
        .await
        .expect("a count");
    assert_eq!(earlier, 0);

    let none = say(&site, &quill, &older, Value::Null).await;
    none.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.read(&older).await.body.get("area"), None);
    // A deletion takes the place along.
    say(&site, &quill, &older, json!("de"))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.delete(quill.account, &older)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert!(about(&site, "de", "").await.post_ids().is_empty());
    say(&site, &quill, &older, json!("de"))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
}

#[sqlx::test(migrations = false)]
async fn an_id_that_is_no_place_of_the_list_is_refused_and_a_stored_one_reads_as_none(
    pool: PgPool,
) {
    let site = Site::start(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    let post = published(&site, &quill, "First").await;
    for no_place in ["q1", "DE", "", "Leipzig"] {
        let refused = say(&site, &quill, &post, json!(no_place)).await;
        refused.assert_refused(StatusCode::BAD_REQUEST, "malformed");
    }
    let refused = about(&site, "q1", "").await;
    refused.assert_refused(StatusCode::BAD_REQUEST, "malformed");

    sqlx::query("UPDATE posts.posts SET area = 'q1'")
        .execute(&pool)
        .await
        .expect("a place that left the list");
    assert_eq!(site.read(&post).await.body.get("area"), None);
    assert_eq!(
        site.export(quill.account).await[0]["data"].get("area"),
        None
    );
}

#[sqlx::test(migrations = false)]
async fn a_walk_through_a_place_shows_the_posts_about_it_and_what_is_inside(pool: PgPool) {
    let site = Site::start(pool).await;
    let creators = [
        site.creator(account(1), 1).await,
        site.creator(account(2), 2).await,
    ];
    // Germany, Saxony, Leipzig in it, Bavaria, and France.
    let areas = ["de", "de-sn", "fr", "q2079", "de-by", "q2079"];
    let mut posts = Vec::new();
    for (n, area) in areas.into_iter().enumerate() {
        let creator = &creators[n % 2];
        let post = published(&site, creator, &format!("P{n}")).await;
        let said = say(&site, creator, &post, json!(area)).await;
        said.assert_status(StatusCode::NO_CONTENT);
        posts.insert(0, (area, post));
    }
    let of = |inside: &[&str]| -> Vec<String> {
        let found = posts.iter().filter(|(area, _)| inside.contains(area));
        found.map(|(_, post)| post.clone()).collect()
    };
    for (area, inside) in [
        ("q2079", &["q2079"][..]),
        ("de-sn", &["de-sn", "q2079"]),
        ("fr", &["fr"]),
    ] {
        assert_eq!(
            about(&site, area, "").await.post_ids(),
            of(inside),
            "{area}"
        );
    }
    let germany = of(&["de", "de-sn", "q2079", "de-by"]);
    let first = about(&site, "de", "limit=3").await;
    first.assert_status(StatusCode::OK);
    assert_eq!(first.body["rule"], "newest_first");
    assert_eq!(first.post_ids(), germany[..3]);
    let cursor = first.text("next_cursor").expect("cursor");
    let next = format!("limit=3&cursor={cursor}");
    let rest = about(&site, "de", &next).await;
    assert_eq!(rest.post_ids(), germany[3..]);
    assert_eq!(rest.text("next_cursor"), None);
    // The cursor of a place is none of a topic.
    let topic = format!("/posts/by-topic/music?{next}");
    let refused = site.call("GET", &topic, None).await;
    refused.assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor");

    let list = site.call("GET", "/posts/areas", None).await;
    list.assert_status(StatusCode::OK);
    let saxony = json!({"id": "de-sn", "within": "de",
                        "name": {"en": "Saxony", "de": "Sachsen"}});
    let listed = list.body["areas"].as_array().expect("the places");
    assert!(listed.contains(&saxony));
    assert!(listed.iter().all(|area| area["id"] != "q1"));
}

/// The accounts here keep what they publish for people who are signed in.
struct Closed(Vec<AccountId>);

impl ReadingAccess for Closed {
    fn signed_in_only<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        let closed = accounts.iter().filter(|id| self.0.contains(id));
        let closed = closed.copied().collect();
        Box::pin(async { Ok(closed) })
    }

    fn reading_pass<'a>(&'a self, _conn: &'a mut PgConnection) -> LookupFuture<'a, ReadingPass> {
        Box::pin(async { Err(LookupError::Internal("the test hands out no pass")) })
    }

    fn admits<'a>(&'a self, _conn: &'a mut PgConnection, _: &'a [u8]) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }
}

#[sqlx::test(migrations = false)]
async fn a_place_has_posts_with_ten_from_four_accounts_that_everybody_reads(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let mut creators = Vec::new();
    for seed in 1..=4 {
        creators.push(site.creator(account(seed), seed).await);
    }
    // Ten posts from four accounts, ten from three, and nine from four.
    for (area, posts, accounts) in [("q2079", 10, 4), ("fr", 10, 3), ("de-by", 9, 4)] {
        for n in 0..posts {
            let creator = &creators[n % accounts];
            let post = published(&site, creator, &format!("{area} {n}")).await;
            let said = say(&site, creator, &post, json!(area)).await;
            said.assert_status(StatusCode::NO_CONTENT);
        }
    }
    let found = async |closed: Vec<AccountId>| {
        let state = AppState::new(pool.clone())
            .with_account_standing(TestStanding)
            .with_reading_access(Closed(closed));
        assert_eq!(ws_posts::find_areas(&state).await, Ok(()));
        site.call("GET", "/posts/areas", None).await.body["with_posts"].clone()
    };
    assert_eq!(found(Vec::new()).await, json!(["de", "de-sn", "q2079"]));
    // Bavaria and Leipzig still give Germany enough posts, from three accounts.
    assert_eq!(found(vec![account(4)]).await, json!([]));
}
