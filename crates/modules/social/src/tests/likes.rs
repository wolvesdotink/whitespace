//! Races of likes: two likes at once, a like against an unlike, and a like
//! in flight when its post, its author or its liker is deleted. Each test
//! fixes the order with a test hook and an observed lock wait, as
//! `concurrency.rs` explains, and never with a sleep.
//!
//! The deletions are the stand-ins' of `tests/common`, which take the locks
//! the posts and identity modules take.

use axum::http::StatusCode;
use sqlx::PgPool;
use tokio::task::JoinHandle;
use ws_protocol::{AccountId, ContentId};

use super::common::*;
use super::gated_site;
use crate::hooks::Point;

const QUILL: u8 = 1;
const MOSS: u8 = 2;

fn spawn_like(site: &Site, liker: AccountId, post: ContentId, like: bool) -> JoinHandle<Reply> {
    let site = site.clone();
    tokio::spawn(async move {
        if like {
            site.like(liker, post).await
        } else {
            site.unlike(liker, post).await
        }
    })
}

async fn join<T>(task: JoinHandle<T>) -> T {
    task.await.unwrap_or_else(|err| panic!("{err}"))
}

/// A gated site where quill published `post(1)`, and both accounts are
/// active.
async fn setup(pool: PgPool) -> (Site, std::sync::Arc<super::Gates>, ContentId) {
    let (site, gates) = gated_site(pool).await;
    let quills = post(1);
    TestPosts::publish(&site.pool, quills, account(QUILL)).await;
    TestStanding::add(&site.pool, account(QUILL)).await;
    TestStanding::add(&site.pool, account(MOSS)).await;
    (site, gates, quills)
}

#[sqlx::test(migrations = false)]
async fn two_likes_at_once_make_one_like(pool: PgPool) {
    let (site, gates, quills) = setup(pool).await;
    let moss = account(MOSS);
    let gate = gates.arm(Point::LikedPostLocked);
    let first = spawn_like(&site, moss, quills, true);
    gate.reached().await;
    // The second waits for the post's row, then finds the first's like.
    let second = spawn_like(&site, moss, quills, true);
    site.wait_for_lock_waiters(1).await;
    gate.release();
    let (first, second) = (join(first).await, join(second).await);
    first.assert_status(StatusCode::OK);
    assert_eq!(second.status, first.status);
    assert_eq!(second.body, first.body);
    assert_eq!(
        site.walk_likers(account(QUILL), quills, 50).await,
        (1, vec![id(moss)])
    );
    site.assert_like_totals_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn a_like_and_an_unlike_at_once_end_as_the_later_one(pool: PgPool) {
    let (site, gates, quills) = setup(pool).await;
    let moss = account(MOSS);
    // The post's row exists once the post had a like. Before that, an
    // unlike finds no row and changes nothing, so it comes before any
    // like that is inserting the row at the same moment.
    site.like(moss, quills).await.assert_status(StatusCode::OK);
    site.unlike(moss, quills)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    // The like holds the row first, the unlike comes later: not liked.
    let gate = gates.arm(Point::LikedPostLocked);
    let like = spawn_like(&site, moss, quills, true);
    gate.reached().await;
    let unlike = spawn_like(&site, moss, quills, false);
    site.wait_for_lock_waiters(1).await;
    gate.release();
    join(like).await.assert_status(StatusCode::OK);
    join(unlike).await.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.liked(moss, &[quills]).await, [false]);

    // Liked again; the unlike holds the row first, the like comes later:
    // liked.
    site.like(moss, quills).await.assert_status(StatusCode::OK);
    let gate = gates.arm(Point::LikedPostLocked);
    let unlike = spawn_like(&site, moss, quills, false);
    gate.reached().await;
    let like = spawn_like(&site, moss, quills, true);
    site.wait_for_lock_waiters(1).await;
    gate.release();
    join(unlike).await.assert_status(StatusCode::NO_CONTENT);
    join(like).await.assert_status(StatusCode::OK);
    assert_eq!(site.liked(moss, &[quills]).await, [true]);
    assert_eq!(
        site.walk_likers(account(QUILL), quills, 50).await,
        (1, vec![id(moss)])
    );
    site.assert_like_totals_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn a_like_in_flight_when_its_post_is_deleted_goes_with_the_post(pool: PgPool) {
    let (site, gates, quills) = setup(pool).await;
    let moss = account(MOSS);
    let gate = gates.arm(Point::ChangeRecorded);
    let like = spawn_like(&site, moss, quills, true);
    gate.reached().await;
    // The deletion waits for the like's lock on the post.
    let pool = site.pool.clone();
    let deletion = tokio::spawn(async move { TestPosts::delete(&pool, quills).await });
    site.wait_for_lock_waiters(1).await;
    gate.release();
    join(like).await.assert_status(StatusCode::OK);
    join(deletion).await;
    // In the window before the handler: the like is stored, and no route
    // shows it.
    assert_eq!(site.like_rows(quills).await, (1, 1));
    assert_eq!(site.liked(moss, &[quills]).await, [false]);
    site.likers(account(QUILL), quills, "")
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    site.run_outbox().await;
    assert_eq!(site.like_rows(quills).await, (0, 0));
}

#[sqlx::test(migrations = false)]
async fn a_like_that_waits_for_a_deletion_of_its_post_is_refused(pool: PgPool) {
    let (site, _gates, quills) = setup(pool).await;
    let moss = account(MOSS);
    let deletion = TestPosts::begin_delete(&site.pool, quills).await;
    let like = spawn_like(&site, moss, quills, true);
    site.wait_for_lock_waiters(1).await;
    TestPosts::finish_delete(deletion, quills).await;
    join(like)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    assert_eq!(site.like_rows(quills).await, (0, 0));
    site.run_outbox().await;
    assert_eq!(site.like_rows(quills).await, (0, 0));
}

/// A like of moss is in flight when `gone` is deleted. The account
/// deletion waits for the like's lock on the standing, and its handler
/// then removes the like.
async fn like_in_flight_at_deletion(pool: PgPool, author_goes: bool) {
    let (site, gates, quills) = setup(pool).await;
    let (quill, moss) = (account(QUILL), account(MOSS));
    let gone = if author_goes { quill } else { moss };
    let gate = gates.arm(Point::ChangeRecorded);
    let like = spawn_like(&site, moss, quills, true);
    gate.reached().await;
    let pool = site.pool.clone();
    let deletion = tokio::spawn(async move { TestStanding::delete(&pool, gone).await });
    site.wait_for_lock_waiters(1).await;
    gate.release();
    join(like).await.assert_status(StatusCode::OK);
    join(deletion).await;
    assert_eq!(site.like_rows(quills).await, (1, 1));
    site.run_outbox().await;
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM social.post_likes")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(left, 0);
    if author_goes {
        assert_eq!(site.like_rows(quills).await, (0, 0));
    } else {
        assert_eq!(site.walk_likers(quill, quills, 50).await, (0, vec![]));
    }
    // A later like of the same pair is refused.
    let again = site.like(moss, quills).await;
    if author_goes {
        again.assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    } else {
        again.assert_refused(StatusCode::GONE, "account_deleted");
    }
    site.assert_like_totals_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn a_like_in_flight_when_its_author_is_deleted_goes_with_the_author(pool: PgPool) {
    like_in_flight_at_deletion(pool, true).await;
}

#[sqlx::test(migrations = false)]
async fn a_like_in_flight_when_its_liker_is_deleted_goes_with_the_liker(pool: PgPool) {
    like_in_flight_at_deletion(pool, false).await;
}

#[sqlx::test(migrations = false)]
async fn the_removal_of_a_posts_likes_commits_each_batch(pool: PgPool) {
    let (site, gates, quills) = setup(pool).await;
    assert_eq!(crate::store::LIKES_BATCH, 100, "adjust the counts below");
    for n in 0..150u32 {
        site.like(many(n), quills)
            .await
            .assert_status(StatusCode::OK);
    }
    TestPosts::delete(&site.pool, quills).await;
    let first = gates.arm(Point::ErasureLocked);
    let pool = site.pool.clone();
    let env = crate::env::Env::default().with_hooks(gates.clone());
    let handler =
        tokio::spawn(async move { crate::store::remove_post_likes(&pool, &quills, &env).await });
    first.reached().await;
    let second = gates.arm(Point::ErasureLocked);
    first.release();
    second.reached().await;
    // The first batch is committed: a crash here leaves the rest for the
    // next delivery, which goes on from there.
    assert_eq!(site.like_rows(quills).await, (50, 1));
    let total: i64 = sqlx::query_scalar("SELECT like_total FROM social.liked_posts")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(total, 50);
    second.release();
    assert!(join(handler).await.is_ok());
    assert_eq!(site.like_rows(quills).await, (0, 0));
}

#[sqlx::test(migrations = false)]
async fn the_removal_is_done_for_a_post_nobody_liked_and_for_a_second_delivery(pool: PgPool) {
    let (site, _gates, quills) = setup(pool).await;
    let unliked = post(2);
    TestPosts::publish(&site.pool, unliked, account(QUILL)).await;
    site.like(account(MOSS), quills)
        .await
        .assert_status(StatusCode::OK);
    TestPosts::delete(&site.pool, quills).await;
    TestPosts::delete(&site.pool, unliked).await;
    // `run_outbox` asserts that both deliveries are done.
    site.run_outbox().await;
    assert_eq!(site.events("posts.post_deleted").await, 2);
    // The same events delivered again find nothing and still succeed.
    let env = crate::env::Env::default();
    for post in [quills, unliked] {
        assert!(
            crate::store::remove_post_likes(&site.pool, &post, &env)
                .await
                .is_ok()
        );
        assert_eq!(site.like_rows(post).await, (0, 0));
    }
}

#[sqlx::test(migrations = false)]
async fn a_like_never_outlives_a_block_made_at_the_same_moment(pool: PgPool) {
    let (site, gates, quills) = setup(pool).await;
    let (quill, moss) = (account(QUILL), account(MOSS));
    let block = || {
        let site = site.clone();
        tokio::spawn(async move { site.block(quill, moss).await })
    };
    // The block is first: the like waits for it and is refused.
    let gate = gates.arm(Point::ChangeRecorded);
    let blocked = block();
    gate.reached().await;
    let like = spawn_like(&site, moss, quills, true);
    site.wait_for_lock_waiters(1).await;
    gate.release();
    join(blocked).await.assert_status(StatusCode::CREATED);
    join(like)
        .await
        .assert_refused(StatusCode::CONFLICT, "like_not_allowed");

    // The like is first: the block waits for it and removes it.
    site.unblock(quill, moss).await;
    let gate = gates.arm(Point::ChangeRecorded);
    let like = spawn_like(&site, moss, quills, true);
    gate.reached().await;
    let blocked = block();
    site.wait_for_lock_waiters(1).await;
    gate.release();
    join(like).await.assert_status(StatusCode::OK);
    join(blocked).await.assert_status(StatusCode::CREATED);
    assert_eq!(site.like_rows(quills).await, (0, 1));
}
