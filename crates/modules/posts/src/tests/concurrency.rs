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

/// The record a publication answered with verifies and gets served, as
/// `PublishedPost::verify_bytes` checks it, at `now`.
async fn assert_served(site: &Site, envelope: &[u8], now: u64) {
    let media_key = ws_posts::HubMediaKey::from_seed(&MEDIA_SEED);
    let read = site.read(&post_id(envelope)).await;
    site.verify_read(&read, media_key.verifying_key(), now)
        .await;
}

/// Two publications and a revocation through the interleaving that would
/// close a cycle if the receipt reading locked the clock row: the first
/// publication read its receipt time while the clock moved forward and
/// waits for the counter; the second holds the counter and moves the
/// stored clock forward; a revocation of the first one's key waits for
/// that key, and a revocation of another key waits for the clock row.
/// Every operation finishes, and the times keep their order.
#[sqlx::test(migrations = false)]
async fn two_publications_and_revocations_wait_for_each_other_in_no_cycle(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let lark = site.creator(account(3), 3).await;
    // Records the hub media key and stores START in the clock, so the
    // counter and the clock row are the only rows the publications below
    // can wait for.
    site.publish(&lark, &lark.post("Records the media key."))
        .await
        .assert_status(StatusCode::CREATED);
    let a = quill.post("Waits for the counter.");
    let b = wren.post("Holds the counter.");

    // The system time is ahead of the stored clock, so a reading that
    // stores it locks the clock row.
    site.set_clock(START + 4).await;
    let checked = gates.arm(Point::PublishChecked);
    let first = spawn_publish(&site, &quill, &a);
    checked.reached().await;
    // The first holds its key and read its receipt time, START + 4,
    // without storing it.
    let revoke_first = spawn_revoke(&site, quill.key_id());
    site.wait_for_lock_waiters(1).await;
    // The second takes the counter and stores START + 4: it holds the
    // clock row. Were the first holding the clock row, the second would
    // wait for it here and never reach the gate.
    let locked = gates.arm(Point::PublishLocked);
    let second = spawn_publish(&site, &wren, &b);
    locked.reached().await;
    // A revocation of another key waits for the clock row.
    let revoke_other = spawn_revoke(&site, lark.key_id());
    site.wait_for_lock_waiters(2).await;
    site.set_clock(START + 6).await;
    // The first now waits for the counter, which the second holds.
    checked.release();
    site.wait_for_lock_waiters(3).await;
    locked.release();

    let second = join(second).await;
    second.assert_status(StatusCode::CREATED);
    let first = join(first).await;
    first.assert_status(StatusCode::CREATED);
    let r_first = join(revoke_first).await;
    let r_other = join(revoke_other).await;

    assert_eq!(signed_times(&second.record()), (START + 4, START + 4));
    assert_eq!(signed_times(&first.record()), (START + 4, START + 6));
    // The revocation of the first one's key read the clock after the first
    // stored its publication time, so R is not before it.
    assert_eq!(r_first, START + 6);
    // The other revocation reads the clock in a statement of its own, after
    // the second committed START + 4 and before or after the first commits
    // START + 6. Both readings are valid, and no other is.
    assert!(r_other == START + 4 || r_other == START + 6, "{r_other}");
    // R is after the receipt time, so the hub serves the post.
    assert_served(&site, &a, START + 6).await;
    assert_eq!(
        site.signed_times_by_seq().await,
        [START, START + 4, START + 6]
    );
}

/// A revocation that comes in between the receipt reading and the
/// publication waits for the publication's lock on the key, and reads the
/// clock after the publication stored its time: R is never before the
/// publication time, so never before the receipt time. With the clock
/// unmoved, R equals the receipt time, and the hub withholds the post.
#[sqlx::test(migrations = false)]
async fn a_revocation_after_the_receipt_reading_at_the_receipt_time_withholds(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Received at R.");

    let gate = gates.arm(Point::PublishChecked);
    let publish = spawn_publish(&site, &quill, &envelope);
    gate.reached().await;
    let revoke = spawn_revoke(&site, quill.key_id());
    site.wait_for_lock_waiters(1).await;
    gate.release();

    let publish = join(publish).await;
    publish.assert_status(StatusCode::CREATED);
    let (received, published) = signed_times(&publish.record());
    assert_eq!((received, published), (START, START));
    let r = join(revoke).await;
    assert!(
        r >= published,
        "R {r} before the publication time {published}"
    );
    assert_eq!(r, received);
    site.read(&post_id(&envelope))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
}

/// As above, with the clock moved on while the publication runs: the
/// receipt time stays the earlier reading, R is the later one, and the
/// hub serves the post.
#[sqlx::test(migrations = false)]
async fn a_revocation_after_the_receipt_reading_later_by_the_clock_leaves_it_served(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Received before R.");

    let gate = gates.arm(Point::PublishChecked);
    let publish = spawn_publish(&site, &quill, &envelope);
    gate.reached().await;
    let revoke = spawn_revoke(&site, quill.key_id());
    site.wait_for_lock_waiters(1).await;
    site.set_clock(START + 2).await;
    gate.release();

    let publish = join(publish).await;
    publish.assert_status(StatusCode::CREATED);
    assert_eq!(signed_times(&publish.record()), (START, START + 2));
    let r = join(revoke).await;
    assert_eq!(r, START + 2);
    assert_served(&site, &envelope, START + 2).await;
}

/// A copy of a publication that arrives while the first waits for the
/// counter waits for the post id, and gets the first record, with the
/// first receipt time. A retry later gets the same record.
#[sqlx::test(migrations = false)]
async fn a_copy_that_arrives_while_the_first_waits_for_the_counter_gets_its_record(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    site.publish(&wren, &wren.post("Records the media key."))
        .await
        .assert_status(StatusCode::CREATED);
    let envelope = quill.post("Sent twice.");

    // Another publication holds the counter.
    let locked = gates.arm(Point::PublishLocked);
    let holder = spawn_publish(&site, &wren, &wren.post("Holds the counter."));
    locked.reached().await;
    // The first copy reads its receipt time and waits for the counter.
    let first = spawn_publish(&site, &quill, &envelope);
    site.wait_for_lock_waiters(1).await;
    // The clock moves on, and the second copy waits for the post id.
    site.set_clock(START + 5).await;
    let second = spawn_publish(&site, &quill, &envelope);
    site.wait_for_lock_waiters(2).await;
    locked.release();

    join(holder).await.assert_status(StatusCode::CREATED);
    let first = join(first).await;
    first.assert_status(StatusCode::CREATED);
    let second = join(second).await;
    second.assert_status(StatusCode::OK);
    assert_eq!(second.record(), first.record());
    assert_eq!(signed_times(&first.record()), (START, START + 5));

    site.set_clock(START + 8).await;
    let retry = site.publish(&quill, &envelope).await;
    retry.assert_status(StatusCode::OK);
    assert_eq!(retry.record(), first.record());
    assert_eq!(site.rows().await, 3);
    assert_eq!(site.events("posts.post_published").await, 3);
    assert_served(&site, &envelope, START + 8).await;
}
