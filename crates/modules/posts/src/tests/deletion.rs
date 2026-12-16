//! Races between an account deletion and the module's writes: a
//! publication and a deletion of a post, each in flight at the account
//! deletion, and each arriving while the account deletion holds its
//! locks.
//!
//! The account deletion is the stand-in of `tests/common`, which takes
//! the locks the identity module takes: the account's row, then its
//! device keys. A test fixes which side goes first with a test hook or by
//! holding the deletion's transaction open, and proves the other side
//! waits by counting the backends Postgres reports waiting for a lock. No
//! test sleeps.

use axum::http::StatusCode;
use sqlx::PgPool;

use super::common::*;
use super::gated_site;
use crate::hooks::Point;

/// A publication that holds its signing key commits before the account
/// deletion can lock the key, so the handler sees and removes the post.
#[sqlx::test(migrations = false)]
async fn a_publication_in_flight_commits_before_the_deletion_and_is_erased(pool: PgPool) {
    let (site, gates) = gated_site(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    TestStanding::add(&pool, quill.account).await;
    let envelope = quill.post("In flight.");
    let gate = gates.arm(Point::PublishChecked);
    let publish = {
        let site = site.clone();
        let account = quill.account;
        let envelope = envelope.clone();
        tokio::spawn(async move { site.publish_as(account, &envelope).await })
    };
    gate.reached().await;
    let deletion = {
        let pool = pool.clone();
        let account = quill.account;
        tokio::spawn(async move { TestStanding::delete(&pool, account).await })
    };
    site.wait_for_lock_waiters(1).await;
    gate.release();
    publish
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .assert_status(StatusCode::CREATED);
    deletion.await.unwrap_or_else(|err| panic!("{err}"));

    site.read(&post_id(&envelope))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    assert_eq!(site.rows_of(quill.account).await, 1, "not yet erased");
    site.run_outbox().await;
    assert_eq!(site.rows_of(quill.account).await, 0);
    assert!(site.all_events().await.is_empty());
}

/// A deletion of a post that holds the account's standing commits before
/// the account deletion, and its event goes with the erasure.
#[sqlx::test(migrations = false)]
async fn a_post_deletion_in_flight_commits_before_the_account_deletion(pool: PgPool) {
    let (site, gates) = gated_site(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    TestStanding::add(&pool, quill.account).await;
    let envelope = quill.post("Deleted in flight.");
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let gate = gates.arm(Point::DeleteLocked);
    let delete = {
        let site = site.clone();
        let account = quill.account;
        let id = post_id(&envelope);
        tokio::spawn(async move { site.delete(account, &id).await })
    };
    gate.reached().await;
    let deletion = {
        let pool = pool.clone();
        let account = quill.account;
        tokio::spawn(async move { TestStanding::delete(&pool, account).await })
    };
    site.wait_for_lock_waiters(1).await;
    gate.release();
    delete
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .assert_status(StatusCode::NO_CONTENT);
    deletion.await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(site.events("posts.post_deleted").await, 1);

    site.run_outbox().await;
    assert_eq!(site.rows_of(quill.account).await, 0);
    assert!(site.all_events().await.is_empty());
}

/// A publication and a deletion of a post that arrive while the account
/// deletion holds its locks wait, and are refused once it commits: they
/// write nothing and publish no event.
#[sqlx::test(migrations = false)]
async fn writes_that_wait_for_the_account_deletion_are_refused(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    TestStanding::add(&pool, quill.account).await;
    let published = quill.post("Published before.");
    site.publish(&quill, &published)
        .await
        .assert_status(StatusCode::CREATED);
    let id = quill.account.as_bytes().to_vec();
    let mut deletion = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    for sql in [
        "SELECT 1 FROM test_identity.accounts WHERE account = $1 FOR UPDATE",
        "SELECT 1 FROM test_directory.devices WHERE account = $1 ORDER BY key_id FOR UPDATE",
        "DELETE FROM test_directory.devices WHERE account = $1",
        "DELETE FROM test_identity.accounts WHERE account = $1",
        "INSERT INTO test_identity.deleted (account) VALUES ($1)",
    ] {
        sqlx::query(sql)
            .bind(&id)
            .execute(&mut *deletion)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
    ws_core::erase_account(&mut deletion, &quill.account)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let publish = {
        let site = site.clone();
        let account = quill.account;
        let envelope = quill.post("Waits for the deletion.");
        tokio::spawn(async move { site.publish_as(account, &envelope).await })
    };
    let delete = {
        let site = site.clone();
        let account = quill.account;
        let id = post_id(&published);
        tokio::spawn(async move { site.delete(account, &id).await })
    };
    site.wait_for_lock_waiters(2).await;
    deletion
        .commit()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    publish
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    delete
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .assert_refused(StatusCode::GONE, "account_deleted");
    assert_eq!(
        site.rows_of(quill.account).await,
        1,
        "only the post of before"
    );
    assert_eq!(site.events("posts.post_published").await, 1);
    assert_eq!(site.events("posts.post_deleted").await, 0);
    site.run_outbox().await;
    assert_eq!(site.rows_of(quill.account).await, 0);
}
