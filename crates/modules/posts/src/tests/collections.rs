//! Races between a curator who takes a post into a collection and its author who
//! deletes it or keeps it out, or a moderator who removes it: the curator never
//! counts, whichever comes first.

use axum::body::Body;
use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::task::JoinHandle;
use ws_protocol::ContentId;

use super::common::*;
use super::gated_site;
use crate::hooks::Point;

const PATH: &str = "/posts/staff/collections/07070707070707070707070707070707";

/// Three authors and the collection of a post of each.
async fn three(site: &Site) -> (Vec<(Creator, String)>, Value) {
    let mut posts = Vec::new();
    for seed in 1..=3 {
        let author = site.creator(account(seed), seed).await;
        let envelope = author.post("Moss.");
        site.publish(&author, &envelope).await;
        posts.push((author, post_id(&envelope)));
    }
    let ids: Vec<&String> = posts.iter().map(|(_, id)| id).collect();
    let words = json!({"de": "Moos", "en": "Moss"});
    let wanted = json!({"version": 0, "title": words, "sentence": words,
                        "ends_at": START + 60, "posts": ids});
    (posts, wanted)
}

fn spawn_put(site: &Site, wanted: &Value) -> JoinHandle<Reply> {
    let (site, wanted) = (site.clone(), wanted.clone());
    tokio::spawn(async move { site.staff("PUT", PATH, &wanted).await })
}

fn spawn_delete(site: &Site, author: &Creator, post: &str) -> JoinHandle<Reply> {
    let (site, account, post) = (site.clone(), author.account, post.to_owned());
    tokio::spawn(async move { site.delete(account, &post).await })
}

#[sqlx::test(migrations = false)]
async fn no_collection_takes_a_post_that_its_author_is_deleting(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (posts, wanted) = three(&site).await;
    let gate = gates.arm(Point::DeleteLocked);
    let delete = spawn_delete(&site, &posts[1].0, &posts[1].1);
    gate.reached().await;
    let put = spawn_put(&site, &wanted);
    site.wait_for_lock_waiters(1).await;
    gate.release();
    delete.await.unwrap().assert_status(StatusCode::NO_CONTENT);
    let put = put.await.unwrap();
    put.assert_refused_block(StatusCode::NOT_FOUND, "post_not_found", 1);
    assert_eq!(site.staff_log().await, []);
}

#[sqlx::test(migrations = false)]
async fn a_deletion_that_waits_for_a_curator_takes_the_post_out_again(pool: PgPool) {
    let (site, _gates) = gated_site(pool).await;
    let (posts, wanted) = three(&site).await;
    // The curator holds the posts and waits for the collections.
    let mut held = site.pool.begin().await.unwrap();
    crate::store::collections::lock(&mut held).await.unwrap();
    let put = spawn_put(&site, &wanted);
    site.wait_for_lock_waiters(1).await;
    let delete = spawn_delete(&site, &posts[1].0, &posts[1].1);
    site.wait_for_lock_waiters(2).await;
    held.commit().await.unwrap();
    put.await.unwrap().assert_status(StatusCode::OK);
    delete.await.unwrap().assert_status(StatusCode::NO_CONTENT);
    // Were it still there, the same again would change nothing.
    let mut again = wanted;
    again["version"] = json!(1);
    let refused = spawn_put(&site, &again).await.unwrap();
    refused.assert_refused_block(StatusCode::NOT_FOUND, "post_not_found", 1);
}

fn spawn_leave(site: &Site, author: &Creator, path: String) -> JoinHandle<Reply> {
    let (site, account) = (site.clone(), author.account);
    let body = Body::from(json!({"kept_out": true}).to_string());
    tokio::spawn(async move { site.send(request("PUT", &path, Some(account), body)).await })
}

/// The author counts who leaves with one post or with all, both when the curator
/// has to wait for them and when they have to wait for the curator.
#[sqlx::test(migrations = false)]
async fn an_author_who_leaves_counts_before_a_curator_and_after(pool: PgPool) {
    let (site, _gates) = gated_site(pool).await;
    let (posts, wanted) = three(&site).await;
    let (author, post) = &posts[1];
    for path in [
        format!("/posts/{post}/collections"),
        "/posts/collections/mine".to_owned(),
    ] {
        for author_first in [true, false] {
            // Whoever asks first gets the lock of the collections first.
            let mut held = site.pool.begin().await.unwrap();
            crate::store::collections::lock(&mut held).await.unwrap();
            let start = |curator: bool| {
                if curator {
                    spawn_put(&site, &wanted)
                } else {
                    spawn_leave(&site, author, path.clone())
                }
            };
            let first = start(!author_first);
            site.wait_for_lock_waiters(1).await;
            let second = start(author_first);
            site.wait_for_lock_waiters(2).await;
            held.commit().await.unwrap();
            let (first, second) = (first.await.unwrap(), second.await.unwrap());
            let (put, leave) = if author_first {
                (second, first)
            } else {
                (first, second)
            };
            leave.assert_status(StatusCode::NO_CONTENT);
            if author_first {
                put.assert_refused_block(StatusCode::UNPROCESSABLE_ENTITY, "post_unfit", 1);
            } else {
                put.assert_status(StatusCode::OK);
            }
            // Two are left at most, too few to show.
            let running = site.call("GET", "/posts/collections", None).await;
            assert_eq!(running.body["collections"], json!([]), "{path}");
            let back = Body::from(json!({"kept_out": false}).to_string());
            site.send(request("PUT", &path, Some(author.account), back))
                .await
                .assert_status(StatusCode::NO_CONTENT);
            sqlx::query("DELETE FROM posts.collections")
                .execute(&site.pool)
                .await
                .unwrap();
        }
    }
}

/// The removal counts: the collection refuses the post, or takes it and does not
/// show it.
#[sqlx::test(migrations = false)]
async fn a_removal_counts_before_a_curator_and_after(pool: PgPool) {
    let (site, _gates) = gated_site(pool).await;
    let (posts, wanted) = three(&site).await;
    let post = ContentId::from_text(&posts[1].1).unwrap();
    let mut removal = site.pool.begin().await.unwrap();
    let withheld = crate::store::withhold(&mut removal, &post, [9; 16]).await;
    assert!(withheld.unwrap());
    let put = spawn_put(&site, &wanted);
    site.wait_for_lock_waiters(1).await;
    removal.commit().await.unwrap();
    let put = put.await.unwrap();
    put.assert_refused_block(StatusCode::NOT_FOUND, "post_not_found", 1);

    let mut lifted = site.pool.begin().await.unwrap();
    crate::store::lift(&mut lifted, &post, [9; 16], None)
        .await
        .unwrap();
    lifted.commit().await.unwrap();
    let mut held = site.pool.begin().await.unwrap();
    crate::store::collections::lock(&mut held).await.unwrap();
    let put = spawn_put(&site, &wanted);
    site.wait_for_lock_waiters(1).await;
    let pool = site.pool.clone();
    let removal = tokio::spawn(async move {
        let mut removal = pool.begin().await.unwrap();
        let withheld = crate::store::withhold(&mut removal, &post, [8; 16]).await;
        removal.commit().await.unwrap();
        withheld.unwrap()
    });
    site.wait_for_lock_waiters(2).await;
    held.commit().await.unwrap();
    put.await.unwrap().assert_status(StatusCode::OK);
    assert!(removal.await.unwrap());
    let running = site.call("GET", "/posts/collections", None).await;
    assert_eq!(running.body["collections"], json!([]));
}
