//! The topic of a post: who says it, who finds the post by it.

use crate::common;

use axum::body::Body;
use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;

async fn publish_about(site: &Site, creator: &Creator, text: &str, topic: &str) -> (Reply, String) {
    let envelope = creator.post(text);
    let id = post_id(&envelope);
    let body = json!({ "post": b64(&envelope), "topic": topic }).to_string();
    let reply = site.put_raw(creator.account, &id, body.into_bytes()).await;
    (reply, id)
}

async fn change(site: &Site, creator: &Creator, post: &str, topic: Value) -> Reply {
    let body = Body::from(json!({ "topic": topic }).to_string());
    let path = format!("/posts/{post}/topic");
    site.send(request("PUT", &path, Some(creator.account), body))
        .await
}

async fn about(site: &Site, topic: &str, query: &str) -> Reply {
    let path = with_query(&format!("/posts/by-topic/{topic}"), query);
    site.call("GET", &path, None).await
}

#[sqlx::test(migrations = false)]
async fn only_the_author_changes_a_topic_and_the_post_keeps_its_place_in_time(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let stranger = site.creator(account(2), 2).await;
    let (published, older) = publish_about(&site, &quill, "First", "music").await;
    published.assert_status(StatusCode::CREATED);
    let (_, newer) = publish_about(&site, &quill, "Second", "film").await;
    let record = site.read(&older).await;
    assert_eq!(record.body["topic"], "music");

    let refused = change(&site, &stranger, &older, json!("film")).await;
    refused.assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    change(&site, &quill, &older, json!("film"))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let read = site.read(&older).await;
    assert_eq!(read.body["topic"], "film");
    assert_eq!(read.body["publication"], record.body["publication"]);
    let both = [newer, older.clone()];
    assert_eq!(site.account_page(quill.account, "").await.post_ids(), both);
    assert_eq!(about(&site, "film", "").await.post_ids(), both);
    assert!(about(&site, "music", "").await.post_ids().is_empty());
    let exported = site.export(quill.account).await;
    assert_eq!(exported[0]["data"]["topic"], "film");

    change(&site, &quill, &older, Value::Null)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.read(&older).await.body.get("topic"), None);
    // A deletion takes the topic along.
    site.delete(quill.account, &both[0])
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert!(about(&site, "film", "").await.post_ids().is_empty());
    change(&site, &quill, &both[0], json!("film"))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
}

#[sqlx::test(migrations = false)]
async fn a_word_that_is_no_topic_is_refused_everywhere(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let (published, _) = publish_about(&site, &quill, "First", "gossip").await;
    published.assert_refused(StatusCode::BAD_REQUEST, "malformed");
    let (_, post) = publish_about(&site, &quill, "Second", "music").await;
    change(&site, &quill, &post, json!("gossip"))
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    about(&site, "gossip", "")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
}

#[sqlx::test(migrations = false)]
async fn a_walk_shows_what_everybody_says_about_a_topic_newest_first(pool: PgPool) {
    let site = Site::start(pool).await;
    let creators = [
        site.creator(account(1), 1).await,
        site.creator(account(2), 2).await,
    ];
    let mut newest_first = Vec::new();
    for n in 0..5 {
        let topic = if n == 2 { "food" } else { "music" };
        let (_, post) = publish_about(&site, &creators[n % 2], &format!("P{n}"), topic).await;
        if topic == "music" {
            newest_first.insert(0, post);
        }
    }
    let first = about(&site, "music", "limit=3").await;
    first.assert_status(StatusCode::OK);
    assert_eq!(first.body["rule"], "newest_first");
    assert_eq!(first.post_ids(), newest_first[..3]);
    let cursor = first.text("next_cursor").expect("cursor");
    let rest = about(&site, "music", &format!("limit=3&cursor={cursor}")).await;
    assert_eq!(rest.post_ids(), newest_first[3..]);
    assert_eq!(rest.text("next_cursor"), None);

    // A highlight has its topic, and no place in the topic's list.
    let envelope = creators[0].post("Kept");
    let kept = post_id(&envelope);
    let body = json!({ "post": b64(&envelope), "topic": "music", "highlight": true });
    let put = site.put_raw(creators[0].account, &kept, body.to_string().into_bytes());
    put.await.assert_status(StatusCode::CREATED);
    assert_eq!(site.read(&kept).await.body["topic"], "music");
    assert_eq!(about(&site, "music", "").await.post_ids(), newest_first);
}
