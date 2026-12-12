//! Races: two copies of one publication, a publication and a deletion of
//! the same post, and a publication and a revocation of its signing key.
//!
//! Each test fixes the order with a test hook (`crate::hooks`): it arms a
//! named point, waits until an operation reached it and stops there,
//! starts the other operation, waits until Postgres reports it waiting for
//! a lock, and then releases the first. Where the order must go the other
//! way, the test holds the lock in its own transaction instead. No test
//! sleeps for a fixed time.

use axum::http::StatusCode;
use sqlx::PgPool;
use tokio::task::JoinHandle;
use ws_protocol::KeyId;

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

fn spawn_delete(site: &Site, creator: &Creator, id: &str) -> JoinHandle<Reply> {
    let site = site.clone();
    let account = creator.account;
    let id = id.to_owned();
    tokio::spawn(async move { site.delete(account, &id).await })
}

fn spawn_revoke(site: &Site, key_id: KeyId) -> JoinHandle<u64> {
    let site = site.clone();
    tokio::spawn(async move { site.revoke(key_id).await })
}

#[sqlx::test(migrations = false)]
async fn two_copies_of_one_publication_publish_it_once(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Sent twice.");

    let gate = gates.arm(Point::PublishRecorded);
    let first = spawn_publish(&site, &quill, &envelope);
    gate.reached().await;
    // The first has written the post and not committed. The second waits
    // for the lock of the post id.
    site.set_clock(START + 30).await;
    let second = spawn_publish(&site, &quill, &envelope);
    site.wait_for_lock_waiters(1).await;
    gate.release();

    let first = join(first).await;
    first.assert_status(StatusCode::CREATED);
    let second = join(second).await;
    second.assert_status(StatusCode::OK);
    assert_eq!(second.record(), first.record());
    assert_eq!(site.rows().await, 1);
    assert_eq!(site.events("posts.post_published").await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_deletion_that_waits_for_a_publication_deletes_the_post(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Published, then deleted.");
    let id = post_id(&envelope);

    let gate = gates.arm(Point::PublishRecorded);
    let publish = spawn_publish(&site, &quill, &envelope);
    gate.reached().await;
    let delete = spawn_delete(&site, &quill, &id);
    site.wait_for_lock_waiters(1).await;
    gate.release();

    join(publish).await.assert_status(StatusCode::CREATED);
    join(delete).await.assert_status(StatusCode::NO_CONTENT);
    site.read(&id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    site.publish(&quill, &envelope)
        .await
        .assert_refused(StatusCode::CONFLICT, "post_deleted");
    assert_eq!(site.events("posts.post_published").await, 1);
    assert_eq!(site.events("posts.post_deleted").await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_publication_that_waits_for_a_deletion_of_its_post_is_refused(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Deleted while retried.");
    let id = post_id(&envelope);
    let first = site.publish(&quill, &envelope).await;
    first.assert_status(StatusCode::CREATED);

    // A retry waits for a deletion that holds the post id.
    let gate = gates.arm(Point::DeleteLocked);
    let delete = spawn_delete(&site, &quill, &id);
    gate.reached().await;
    let retry = spawn_publish(&site, &quill, &envelope);
    site.wait_for_lock_waiters(1).await;
    gate.release();

    join(delete).await.assert_status(StatusCode::NO_CONTENT);
    join(retry)
        .await
        .assert_refused(StatusCode::CONFLICT, "post_deleted");
    assert_eq!(site.rows().await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_deletion_before_the_first_publication_finds_nothing(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Not there yet.");
    let id = post_id(&envelope);

    let gate = gates.arm(Point::DeleteLocked);
    let delete = spawn_delete(&site, &quill, &id);
    gate.reached().await;
    let publish = spawn_publish(&site, &quill, &envelope);
    site.wait_for_lock_waiters(1).await;
    gate.release();

    join(delete)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    join(publish).await.assert_status(StatusCode::CREATED);
    site.read(&id).await.assert_status(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn a_revocation_that_waits_for_a_publication_dates_r_at_its_receipt_time(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Received at R.");
    let id = post_id(&envelope);

    // The publication holds the shared lock of its key and read the clock.
    let gate = gates.arm(Point::PublishLocked);
    let publish = spawn_publish(&site, &quill, &envelope);
    gate.reached().await;
    let revoke = spawn_revoke(&site, quill.key_id());
    site.wait_for_lock_waiters(1).await;
    gate.release();

    // The publication commits first, so the revocation reads the same
    // clock: R equals the receipt time. The post was published, and the
    // hub no longer serves it.
    join(publish).await.assert_status(StatusCode::CREATED);
    assert_eq!(join(revoke).await, START);
    site.read(&id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    assert!(
        site.account_page(quill.account, "")
            .await
            .post_ids()
            .is_empty()
    );
    // A retry is now refused: R is at the recorded receipt time.
    site.publish(&quill, &envelope)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
}

#[sqlx::test(migrations = false)]
async fn a_revocation_later_by_the_clock_leaves_the_post_served(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Received before R.");
    let id = post_id(&envelope);

    let gate = gates.arm(Point::PublishLocked);
    let publish = spawn_publish(&site, &quill, &envelope);
    gate.reached().await;
    site.set_clock(START + 1).await;
    let revoke = spawn_revoke(&site, quill.key_id());
    site.wait_for_lock_waiters(1).await;
    gate.release();

    join(publish).await.assert_status(StatusCode::CREATED);
    assert_eq!(join(revoke).await, START + 1);
    site.read(&id).await.assert_status(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn a_publication_that_waits_for_a_revocation_is_refused(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Too late.");

    // A revocation holds the key's row and has not read the clock yet.
    let mut revocation = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT 1 FROM test_directory.devices WHERE key_id = $1 FOR NO KEY UPDATE")
        .bind(&quill.key_id().as_bytes()[..])
        .execute(&mut *revocation)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let publish = spawn_publish(&site, &quill, &envelope);
    site.wait_for_lock_waiters(1).await;
    sqlx::query(
        "UPDATE test_directory.devices SET revoked_at = (SELECT value FROM test_directory.clock)
         WHERE key_id = $1",
    )
    .bind(&quill.key_id().as_bytes()[..])
    .execute(&mut *revocation)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    revocation
        .commit()
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    // The publication then sees R, which is at its clock reading.
    join(publish)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    assert_eq!(site.rows().await, 0);
    assert_eq!(site.events("posts.post_published").await, 0);
}
