//! Refreshing the feed while publications run: what decides that a post
//! is new is its sequence number, which follows the order of the commits,
//! and not its place in the display order.
//!
//! Each test fixes the order with a test hook (`crate::hooks`) and the
//! clock with the stand-in directory. No test sleeps for a fixed time.

use axum::http::StatusCode;
use sqlx::PgPool;
use tokio::task::JoinHandle;
use ws_protocol::AccountId;

use super::common::*;
use super::gated_site;
use crate::hooks::Point;

async fn join<T>(task: JoinHandle<T>) -> T {
    task.await.unwrap_or_else(|err| panic!("{err}"))
}

fn spawn_publish(site: &Site, creator: &Creator, envelope: &[u8]) -> JoinHandle<Reply> {
    let site = site.clone();
    let account = creator.account;
    let envelope = envelope.to_vec();
    tokio::spawn(async move { site.publish_as(account, &envelope).await })
}

/// The mark of the first page of `reader`'s feed, and its posts.
async fn first_page(site: &Site, reader: AccountId) -> (String, Vec<String>) {
    let reply = site.feed(reader, "").await;
    let mark = reply.text("mark").unwrap_or_else(|| panic!("no mark"));
    (mark, reply.post_ids())
}

/// The posts new since `mark`, in one page, which must catch up.
async fn new_since(site: &Site, reader: AccountId, mark: &str) -> Vec<String> {
    let reply = site.feed(reader, &format!("since={mark}&limit=50")).await;
    assert_eq!(reply.body["caught_up"], true, "{:#}", reply.body);
    reply.post_ids()
}

#[sqlx::test(migrations = false)]
async fn a_publication_that_reads_its_time_first_and_commits_last_is_new(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    site.follow(reader, wren.account).await;
    let early = quill.post("Read the clock first.");
    let late = wren.post_at(&["Committed first."], START + 5);

    // The first publication reads the clock at START and stops before it
    // takes its sequence number.
    let gate = gates.arm(Point::PublishLocked);
    let first = spawn_publish(&site, &quill, &early);
    gate.reached().await;
    // The second reads a later clock and commits.
    site.set_clock(START + 5).await;
    site.publish(&wren, &late)
        .await
        .assert_status(StatusCode::CREATED);
    let (mark, shown) = first_page(&site, reader).await;
    assert_eq!(shown, [post_id(&late)]);

    // The first commits now, with the earlier publication time, so it
    // lands below the post already shown. It is still new.
    gate.release();
    join(first).await.assert_status(StatusCode::CREATED);
    assert_eq!(new_since(&site, reader, &mark).await, [post_id(&early)]);
}

#[sqlx::test(migrations = false)]
async fn no_lower_number_becomes_visible_after_a_higher_one(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    site.follow(reader, wren.account).await;
    // A publication of an account the reader does not follow records the
    // hub media key, so that the counter is the only row the second
    // publication below can wait for.
    let other = site.creator(account(4), 4).await;
    site.publish(&other, &other.post("Records the media key."))
        .await
        .assert_status(StatusCode::CREATED);
    let (mark, shown) = first_page(&site, reader).await;
    assert!(shown.is_empty());
    let a = quill.post("Holds the counter.");
    let b = wren.post("Waits for it.");

    // The first publication took its number and holds the counter. The
    // second waits for the counter, so it cannot commit a higher number
    // before the first commits its lower one.
    let gate = gates.arm(Point::PublishCounted);
    let first = spawn_publish(&site, &quill, &a);
    gate.reached().await;
    let second = spawn_publish(&site, &wren, &b);
    site.wait_for_lock_waiters(1).await;
    // It waits in the counter update.
    let waiting: Vec<String> = sqlx::query_scalar(
        "SELECT a.query FROM pg_stat_activity a
         WHERE a.datname = current_database()
           AND a.pid IN (SELECT pid FROM pg_locks WHERE NOT granted)",
    )
    .fetch_all(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert!(waiting[0].contains("publication_counter"), "{waiting:?}");
    // A refresh now sees neither.
    let (between, shown) = first_page(&site, reader).await;
    assert!(shown.is_empty());
    assert_eq!(between, mark);
    gate.release();
    join(first).await.assert_status(StatusCode::CREATED);
    join(second).await.assert_status(StatusCode::CREATED);

    let mut new = new_since(&site, reader, &between).await;
    new.sort_unstable();
    let mut expected = vec![post_id(&a), post_id(&b)];
    expected.sort_unstable();
    assert_eq!(new, expected);
}
