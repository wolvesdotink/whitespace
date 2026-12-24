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
use ws_core::PublishedPosts;
use ws_protocol::{AccountId, ContentId};

use super::common::*;
use super::gated_site;
use crate::PostsRecords;
use crate::hooks::Point;
use crate::ordering::EXPLORE_PERIOD_SECS;
use crate::store::{delete_row, index};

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

/// The social module asks for a post through [`crate::PostsRecords`]
/// before it records a like. A lookup that arrives while the post's
/// deletion holds the post id waits, and then finds the post gone, so no
/// like of a deleted post is recorded after its event.
#[sqlx::test(migrations = false)]
async fn a_post_lookup_that_waits_for_the_post_s_deletion_finds_it_gone(pool: PgPool) {
    let (site, gates) = gated_site(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    TestStanding::add(&pool, quill.account).await;
    let envelope = quill.post("Liked while deleted.");
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let id = post_id(&envelope);
    assert_eq!(lookup(&pool, &id).await, Some(quill.account));
    let gate = gates.arm(Point::DeleteLocked);
    let delete = {
        let site = site.clone();
        let account = quill.account;
        let id = id.clone();
        tokio::spawn(async move { site.delete(account, &id).await })
    };
    gate.reached().await;
    let looked_up = {
        let pool = pool.clone();
        let id = id.clone();
        tokio::spawn(async move { lookup(&pool, &id).await })
    };
    site.wait_for_lock_waiters(1).await;
    gate.release();
    delete
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(looked_up.await.unwrap_or_else(|err| panic!("{err}")), None);
}

/// A deletion of a post waits for a like that holds the post id, so the
/// like commits first and the deletion's event comes after it.
#[sqlx::test(migrations = false)]
async fn a_post_deletion_waits_for_a_lookup_that_holds_the_post(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    TestStanding::add(&pool, quill.account).await;
    let envelope = quill.post("Liked first.");
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let id = post_id(&envelope);
    let mut like = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let found = PostsRecords::default()
        .lock_post(&mut like, &content_id(&id), None)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(found, Some(quill.account));
    let delete = {
        let site = site.clone();
        let account = quill.account;
        let id = id.clone();
        tokio::spawn(async move { site.delete(account, &id).await })
    };
    site.wait_for_lock_waiters(1).await;
    assert_eq!(site.events("posts.post_deleted").await, 0);
    like.commit().await.unwrap_or_else(|err| panic!("{err}"));
    delete
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.events("posts.post_deleted").await, 1);
}

fn content_id(text: &str) -> ContentId {
    ContentId::from_text(text).unwrap_or_else(|err| panic!("{err}"))
}

/// [`PublishedPosts::lock_post`] in a transaction of its own.
async fn lookup(pool: &PgPool, id: &str) -> Option<AccountId> {
    let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let found = PostsRecords::default()
        .lock_post(&mut tx, &content_id(id), None)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx.rollback().await.unwrap_or_else(|err| panic!("{err}"));
    found
}

/// The erasure of an account removes a post between the explore draw's
/// choice and its insert, and another erasure still holds its own: the draw
/// waits for neither and stores the sample without the two posts.
#[sqlx::test(migrations = false)]
async fn a_post_erased_during_the_explore_draw_is_not_in_the_sample(pool: PgPool) {
    let (site, gates) = gated_site(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    let moss = site.creator(account(2), 2).await;
    TestStanding::add(&pool, quill.account).await;
    let (kept, held) = (moss.post("Kept."), moss.post("Held."));
    for (creator, envelope) in [
        (&quill, &quill.post("Erased.")),
        (&moss, &kept),
        (&moss, &held),
    ] {
        site.publish(creator, envelope)
            .await
            .assert_status(StatusCode::CREATED);
    }
    site.set_clock(START + EXPLORE_PERIOD_SECS).await;

    let gate = gates.arm(Point::ExploreChosen);
    let explore = {
        let site = site.clone();
        tokio::spawn(async move { site.call("GET", "/posts/explore", None).await })
    };
    gate.reached().await;
    TestStanding::delete(&pool, quill.account).await;
    site.run_outbox().await;
    assert_eq!(site.rows_of(quill.account).await, 0);
    let mut erasure = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("DELETE FROM posts.posts WHERE post_id = $1")
        .bind(content_id(&post_id(&held)).to_bytes().to_vec())
        .execute(&mut *erasure)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    gate.release();

    let reply = tokio::time::timeout(super::WAIT_LIMIT, explore)
        .await
        .unwrap_or_else(|_| panic!("the draw waits for an erasure"))
        .unwrap_or_else(|err| panic!("{err}"));
    reply.assert_status(StatusCode::OK);
    assert_eq!(reply.post_ids(), [post_id(&kept)]);
}

/// The task read a post without words before its deletion committed. It waits
/// for the row, finds the post deleted and leaves it without words, which the
/// check of the table asks for.
#[sqlx::test(migrations = false)]
async fn storing_the_words_of_a_post_that_is_being_deleted_changes_nothing(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("From before the search.");
    let published = site.publish(&quill, &envelope).await;
    published.assert_status(StatusCode::CREATED);
    let wordless = "UPDATE posts.posts SET words = NULL";
    let done = sqlx::query(wordless).execute(&pool).await;
    done.unwrap_or_else(|err| panic!("{err}"));

    let mut deletion = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let post = ContentId::of(&envelope);
    let deleted = delete_row(&mut deletion, &post, &quill.account).await;
    assert!(deleted.is_ok());
    let (stored, ()) = tokio::join!(index(&pool), async {
        site.wait_for_lock_waiters(1).await;
        let done = deletion.commit().await;
        done.unwrap_or_else(|err| panic!("{err}"));
    });
    assert!(stored.is_ok());
    let left: (bool, bool) = sqlx::query_as("SELECT deleted, words IS NULL FROM posts.posts")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(left, (true, true));
}
