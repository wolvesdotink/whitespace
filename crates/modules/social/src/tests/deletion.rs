//! Races between an account deletion, its handler and the module's
//! writes, and a handler that stops between batches.
//!
//! The deletion is the stand-in of `tests/common`, which takes the locks
//! the identity module takes. A test fixes which side goes first with a
//! test hook or by holding the deletion's transaction open, and proves
//! the other side waits by counting the backends Postgres reports waiting
//! for a lock. No test sleeps.

use std::sync::Arc;

use axum::http::StatusCode;
use sqlx::PgPool;
use ws_protocol::AccountId;

use super::common::*;
use super::{Gates, gated_site};
use crate::env::Env;
use crate::hooks::Point;
use crate::store;

/// A follow that holds the standing of both accounts commits before the
/// deletion of the followee can, so the handler sees and removes it.
#[sqlx::test(migrations = false)]
async fn a_follow_in_flight_commits_before_the_deletion_and_is_erased(pool: PgPool) {
    let (site, gates) = gated_site(pool.clone()).await;
    let (follower, gone) = (account(1), account(2));
    TestStanding::add(&pool, follower).await;
    TestStanding::add(&pool, gone).await;
    let gate = gates.arm(Point::StandingLocked);
    let follow = {
        let site = site.clone();
        tokio::spawn(async move { site.follow(follower, gone).await })
    };
    gate.reached().await;
    let deletion = {
        let pool = pool.clone();
        tokio::spawn(async move { TestStanding::delete(&pool, gone).await })
    };
    site.wait_for_lock_waiters(1).await;
    gate.release();
    follow
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .assert_status(StatusCode::CREATED);
    deletion.await.unwrap_or_else(|err| panic!("{err}"));

    assert_eq!(
        site.following(follower, "").await.accounts(),
        Vec::<String>::new()
    );
    assert_eq!(site.rows_naming(gone).await, (1, 1), "not yet erased");
    site.run_outbox().await;
    assert_eq!(site.rows_naming(gone).await, (0, 0));
    assert_eq!(site.counts(follower).await, (0, 0));
    site.assert_counts_match_rows().await;
}

/// Writes that ask for the standing while the deletion holds it wait, and
/// once it commits, a follow of the deleted account is refused and an
/// unfollow changes nothing: no edge lands after the deletion.
#[sqlx::test(migrations = false)]
async fn writes_that_wait_for_the_deletion_add_nothing(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let gone = account(2);
    TestStanding::add(&pool, gone).await;
    site.follow(account(3), gone)
        .await
        .assert_status(StatusCode::CREATED);
    let id = gone.as_bytes().to_vec();
    let mut deletion = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    for sql in [
        "SELECT 1 FROM test_identity.accounts WHERE account = $1 FOR UPDATE",
        "DELETE FROM test_identity.accounts WHERE account = $1",
        "INSERT INTO test_identity.deleted (account) VALUES ($1)",
    ] {
        sqlx::query(sql)
            .bind(&id)
            .execute(&mut *deletion)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
    ws_core::erase_account(&mut deletion, &gone)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let spawn = |caller: AccountId, act: &'static str| {
        let site = site.clone();
        tokio::spawn(async move {
            match act {
                "follow" => site.follow(caller, gone).await,
                _ => site.unfollow(caller, gone).await,
            }
        })
    };
    let follow = spawn(account(1), "follow");
    let unfollow = spawn(account(3), "unfollow");
    site.wait_for_lock_waiters(2).await;
    deletion
        .commit()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    follow
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .assert_refused(StatusCode::GONE, "account_deleted");
    unfollow
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.events("social.unfollowed").await, 0);
    assert_eq!(
        site.rows_naming(gone).await,
        (1, 1),
        "only the follow of before"
    );
    site.run_outbox().await;
    assert_eq!(site.rows_naming(gone).await, (0, 0));
    site.assert_counts_match_rows().await;
}

/// Two deleted accounts that follow each other, erased at once: both
/// batches lock the same rows in the same order, so the second waits and
/// neither deadlocks.
#[sqlx::test(migrations = false)]
async fn two_erasures_of_accounts_that_follow_each_other(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let (a, b) = (account(1), account(2));
    site.follow(a, b).await.assert_status(StatusCode::CREATED);
    site.follow(b, a).await.assert_status(StatusCode::CREATED);
    let gates = Arc::new(Gates::default());
    let env = Env::default().with_hooks(gates.clone());
    let gate = gates.arm(Point::ErasureLocked);
    let spawn = |account: AccountId| {
        let pool = pool.clone();
        let env = env.clone();
        tokio::spawn(async move { store::erase(&pool, &account, &env).await })
    };
    let first = spawn(a);
    gate.reached().await;
    let second = spawn(b);
    site.wait_for_lock_waiters(1).await;
    gate.release();
    for task in [first, second] {
        task.await
            .unwrap_or_else(|err| panic!("{err}"))
            .unwrap_or_else(|err| panic!("{err:?}"));
    }
    assert_eq!(site.rows_naming(a).await, (0, 0));
    assert_eq!(site.rows_naming(b).await, (0, 0));
}

/// A handler that stops in its second batch, as in a crash, keeps the
/// first batch, and the next run finishes the work. A run after that
/// changes nothing.
#[sqlx::test(migrations = false)]
async fn a_handler_stopped_between_batches_goes_on_where_it_stopped(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let gone = account(1);
    let edges = u32::try_from(store::ERASE_BATCH).unwrap_or_else(|err| panic!("{err}")) + 1;
    site.fill_following(gone, edges).await;
    let gates = Arc::new(Gates::default());
    let env = Env::default().with_hooks(gates.clone());
    let first = gates.arm(Point::ErasureLocked);
    let run = {
        let pool = pool.clone();
        let env = env.clone();
        tokio::spawn(async move { store::erase(&pool, &gone, &env).await })
    };
    first.reached().await;
    let second = gates.arm(Point::ErasureLocked);
    first.release();
    second.reached().await;
    run.abort();
    assert!(run.await.is_err_and(|err| err.is_cancelled()));
    assert_eq!(
        site.rows_naming(gone).await,
        (1, 1),
        "the first batch committed"
    );

    store::erase(&pool, &gone, &Env::default())
        .await
        .unwrap_or_else(|err| panic!("{err:?}"));
    assert_eq!(site.rows_naming(gone).await, (0, 0));
    site.assert_counts_match_rows().await;
    store::erase(&pool, &gone, &Env::default())
        .await
        .unwrap_or_else(|err| panic!("{err:?}"));
    assert_eq!(site.rows_naming(gone).await, (0, 0));
}
