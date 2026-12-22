//! Races between writes: the follow limit, the lock order, the counts and
//! the outbox inside the transaction.
//!
//! Two kinds of control make operations overlap without sleeps:
//!
//! - Where a test needs one operation to happen before another, it fixes
//!   that order with a test hook (`crate::hooks`): it arms a named point,
//!   waits until an operation reached it and stops there, starts the other
//!   operation, waits until Postgres reports it waiting for a lock, and
//!   then releases the first.
//! - Where a test only needs operations to overlap, it holds a lock in its
//!   own transaction and waits until Postgres reports the operations
//!   waiting for it. The count proves that they wait, not who goes first,
//!   so these tests accept either winner.
//!
//! The pool of a test database has 5 connections, so a test has at most 3
//! operations wait for its own lock: one connection holds the lock and one
//! counts the waiters.

use axum::http::StatusCode;
use sqlx::PgPool;
use tokio::task::JoinHandle;
use ws_protocol::AccountId;

use super::common::*;
use super::gated_site;
use crate::FOLLOWING_LIMIT;
use crate::hooks::Point;

#[derive(Debug, Clone, Copy)]
enum Op {
    Follow,
    Unfollow,
    Remove,
}

/// Runs `op` from `a` towards `b`: `a` follows `b`, `a` stops following
/// `b`, or `a` removes its follower `b`.
fn spawn(site: &Site, op: Op, a: AccountId, b: AccountId) -> JoinHandle<Reply> {
    let site = site.clone();
    tokio::spawn(async move {
        match op {
            Op::Follow => site.follow(a, b).await,
            Op::Unfollow => site.unfollow(a, b).await,
            Op::Remove => site.remove(a, b).await,
        }
    })
}

async fn join(task: JoinHandle<Reply>) -> Reply {
    task.await.unwrap_or_else(|err| panic!("{err}"))
}

/// Locks the row of `account` in a transaction of the test.
async fn hold_account(
    pool: &PgPool,
    account: AccountId,
) -> sqlx::Transaction<'static, sqlx::Postgres> {
    let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT 1 FROM social.accounts WHERE account = $1 FOR UPDATE")
        .bind(account.as_bytes().to_vec())
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx
}

#[sqlx::test(migrations = false)]
async fn concurrent_follows_never_pass_the_limit(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = account(1);
    site.fill_following(quill, FOLLOWING_LIMIT - 2).await;

    // Three follows of quill wait for quill's row, and room is left for
    // two. Each must read the count once it holds the row.
    let lock = hold_account(&pool, quill).await;
    let tasks: Vec<_> = (10..13)
        .map(|seed| spawn(&site, Op::Follow, quill, account(seed)))
        .collect();
    site.wait_for_lock_waiters(3).await;
    lock.rollback().await.unwrap_or_else(|err| panic!("{err}"));

    let mut statuses = Vec::new();
    for task in tasks {
        let reply = join(task).await;
        if reply.status == StatusCode::CONFLICT {
            reply.assert_refused(StatusCode::CONFLICT, "following_limit_reached");
        }
        statuses.push(reply.status);
    }
    statuses.sort();
    assert_eq!(
        statuses,
        [
            StatusCode::CREATED,
            StatusCode::CREATED,
            StatusCode::CONFLICT
        ]
    );
    assert_eq!(site.counts(quill).await.0, u64::from(FOLLOWING_LIMIT));
    assert_eq!(site.events("social.followed").await, 2);
    site.assert_counts_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn a_follow_that_waits_at_the_limit_sees_the_follow_before_it(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = account(1);
    site.fill_following(quill, FOLLOWING_LIMIT - 1).await;

    let gate = gates.arm(Point::AccountsLocked);
    let first = spawn(&site, Op::Follow, quill, account(10));
    gate.reached().await;
    // The first holds quill's row and has read a count with room for one.
    let second = spawn(&site, Op::Follow, quill, account(11));
    site.wait_for_lock_waiters(1).await;
    gate.release();

    join(first).await.assert_status(StatusCode::CREATED);
    join(second)
        .await
        .assert_refused(StatusCode::CONFLICT, "following_limit_reached");
    assert_eq!(site.counts(quill).await.0, u64::from(FOLLOWING_LIMIT));
    // A follow that exists already succeeds at the limit, and changes
    // nothing.
    site.follow(quill, account(10))
        .await
        .assert_status(StatusCode::OK);
    assert_eq!(site.events("social.followed").await, 1);
    site.assert_counts_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn opposite_follows_take_the_locks_in_one_order(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, moss) = (account(1), account(2));

    // Moss follows quill and stops after its first lock. If the follower's
    // row came first, that would be moss's row, quill's follow would take
    // quill's row and then wait for moss's, and moss would then wait for
    // quill's: a deadlock. In one order, both take quill's row first.
    let gate = gates.arm(Point::FirstAccountLocked);
    let first = spawn(&site, Op::Follow, moss, quill);
    gate.reached().await;
    let second = spawn(&site, Op::Follow, quill, moss);
    site.wait_for_lock_waiters(1).await;
    gate.release();

    join(first).await.assert_status(StatusCode::CREATED);
    join(second).await.assert_status(StatusCode::CREATED);
    assert_eq!(site.counts(quill).await, (1, 1));
    assert_eq!(site.counts(moss).await, (1, 1));
    assert_eq!(site.events("social.followed").await, 2);
    site.assert_counts_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn opposite_removals_and_unfollows_take_the_locks_in_one_order(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, moss) = (account(1), account(2));
    site.follow(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);
    site.follow(moss, quill)
        .await
        .assert_status(StatusCode::CREATED);

    // Moss removes its follower quill, and moss stops following quill:
    // one edge in each direction. The removal stops after its first lock.
    // If the follower's row came first, the removal would hold quill's
    // row and the unfollow moss's row, and each would wait for the other.
    let gate = gates.arm(Point::FirstAccountLocked);
    let first = spawn(&site, Op::Remove, moss, quill);
    gate.reached().await;
    let second = spawn(&site, Op::Unfollow, moss, quill);
    site.wait_for_lock_waiters(1).await;
    gate.release();

    join(first).await.assert_status(StatusCode::NO_CONTENT);
    join(second).await.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.counts(quill).await, (0, 0));
    assert_eq!(site.counts(moss).await, (0, 0));
    assert_eq!(site.events("social.follower_removed").await, 1);
    assert_eq!(site.events("social.unfollowed").await, 1);
    site.assert_counts_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn an_unfollow_that_waits_for_a_follow_sees_it(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, moss) = (account(1), account(2));
    // The rows of both accounts exist. Without them, the unfollow would
    // find no row to wait for and come first, which is also correct.
    site.follow(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);
    site.unfollow(quill, moss)
        .await
        .assert_status(StatusCode::NO_CONTENT);

    let gate = gates.arm(Point::ChangeRecorded);
    let follow = spawn(&site, Op::Follow, quill, moss);
    gate.reached().await;
    let unfollow = spawn(&site, Op::Unfollow, quill, moss);
    site.wait_for_lock_waiters(1).await;
    gate.release();

    join(follow).await.assert_status(StatusCode::CREATED);
    join(unfollow).await.assert_status(StatusCode::NO_CONTENT);
    let topics: Vec<String> = site.all_events().await.into_iter().map(|e| e.0).collect();
    assert_eq!(
        topics,
        [
            "social.followed",
            "social.unfollowed",
            "social.followed",
            "social.unfollowed"
        ]
    );
    assert_eq!(site.counts(quill).await, (0, 0));
    site.assert_counts_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn two_follows_of_one_edge_at_once_make_one_follow(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let (quill, moss) = (account(1), account(2));
    site.follow(moss, account(3))
        .await
        .assert_status(StatusCode::CREATED);
    site.unfollow(moss, account(3))
        .await
        .assert_status(StatusCode::NO_CONTENT);

    // Moss's row exists, quill's does not yet, and quill's id is the
    // smaller. One follow inserts quill's row and then waits for moss's,
    // the other waits for that insert, and then finds the row.
    let lock = hold_account(&pool, moss).await;
    let a = spawn(&site, Op::Follow, quill, moss);
    let b = spawn(&site, Op::Follow, quill, moss);
    site.wait_for_lock_waiters(2).await;
    lock.rollback().await.unwrap_or_else(|err| panic!("{err}"));

    let mut statuses = [join(a).await.status, join(b).await.status];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::CREATED]);
    assert_eq!(site.events("social.followed").await, 2);
    assert_eq!(site.counts(moss).await, (0, 1));
    site.assert_counts_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn a_concurrent_mix_keeps_the_counts_equal_to_the_rows(pool: PgPool) {
    let site = Site::start(pool).await;
    let people: Vec<AccountId> = (1..=4).map(account).collect();
    for &a in &people {
        for &b in &people {
            if a.as_bytes() < b.as_bytes() {
                site.follow(a, b).await.assert_status(StatusCode::CREATED);
            }
        }
    }

    // Every ordered pair gets every operation, several times, all at once.
    let mut tasks = Vec::new();
    for round in 0..3 {
        for (i, &a) in people.iter().enumerate() {
            for (j, &b) in people.iter().enumerate() {
                if a == b {
                    continue;
                }
                let op = [Op::Follow, Op::Unfollow, Op::Remove][(i + j + round) % 3];
                tasks.push(spawn(&site, op, a, b));
            }
        }
    }
    for task in tasks {
        let reply = join(task).await;
        assert!(
            [StatusCode::OK, StatusCode::CREATED, StatusCode::NO_CONTENT].contains(&reply.status),
            "{reply:?}"
        );
    }

    site.assert_counts_match_rows().await;
    for &a in &people {
        let following = site.walk(a, false, 2).await;
        let followers = site.walk(a, true, 2).await;
        let (following_count, follower_count) = site.counts(a).await;
        assert_eq!(following.len() as u64, following_count);
        assert_eq!(followers.len() as u64, follower_count);
        for b in following {
            let b = people
                .iter()
                .copied()
                .find(|&p| id(p) == b)
                .unwrap_or_else(|| panic!("{b}"));
            assert!(site.walk(b, true, 100).await.contains(&id(a)));
        }
    }
    // Each successful change wrote one event: the events add up to the
    // edges that exist now.
    let edges: i64 = sqlx::query_scalar("SELECT count(*) FROM social.follows")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let followed = site.events("social.followed").await;
    let ended =
        site.events("social.unfollowed").await + site.events("social.follower_removed").await;
    assert_eq!(followed - ended, edges);
}

/// A follow of the blocker by the blocked account that runs while the
/// block commits ends as either no follow and a block (the block won) or
/// a follow that the block then ends (the follow won and the block
/// removed it). It never ends as both a follow and a block.
#[sqlx::test(migrations = false)]
async fn a_follow_in_flight_at_a_block_does_not_stand_beside_it(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let (quill, moss) = (account(1), account(2));

    // Both accounts have rows so the follow and the block wait for the
    // same locks instead of racing on inserts.
    site.follow(quill, account(3))
        .await
        .assert_status(StatusCode::CREATED);
    site.follow(moss, account(3))
        .await
        .assert_status(StatusCode::CREATED);
    site.unfollow(quill, account(3))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.unfollow(moss, account(3))
        .await
        .assert_status(StatusCode::NO_CONTENT);

    // Moss tries to follow quill while quill blocks moss. The block
    // locks the smaller id first; the follow does the same. Whichever
    // goes second waits for the first.
    let lock = hold_account(&pool, account(1).min(account(2))).await;
    let follow_task = {
        let site = site.clone();
        tokio::spawn(async move { site.follow(moss, quill).await })
    };
    let block_task = {
        let site = site.clone();
        tokio::spawn(async move { site.block(quill, moss).await })
    };
    site.wait_for_lock_waiters(2).await;
    lock.rollback().await.unwrap_or_else(|err| panic!("{err}"));

    let follow_reply = join(follow_task).await;
    let block_reply = join(block_task).await;

    // The block always succeeds.
    assert!(
        [StatusCode::CREATED, StatusCode::OK].contains(&block_reply.status),
        "block: {:?}",
        block_reply.body
    );

    // The follow either succeeded (and the block removed it) or was
    // refused (the block was in place).
    assert!(
        [StatusCode::CREATED, StatusCode::CONFLICT].contains(&follow_reply.status),
        "follow: {:?}",
        follow_reply.body
    );

    // The end state: the block exists and no follow stands beside it.
    let blocks = site.walk_blocks(quill, 50).await;
    assert_eq!(blocks, [id(moss)]);
    assert!(site.walk(moss, false, 50).await.is_empty());
    assert!(site.walk(quill, true, 50).await.is_empty());
    assert_eq!(site.counts(quill).await, (0, 0));
    assert_eq!(site.counts(moss).await, (0, 0));
    site.assert_counts_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn a_change_and_its_event_commit_together(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, moss) = (account(1), account(2));

    for (op, topic, status) in [
        (Op::Follow, "social.followed", StatusCode::CREATED),
        (Op::Unfollow, "social.unfollowed", StatusCode::NO_CONTENT),
    ] {
        let before = site.is_following(quill, moss).await.body["following"].clone();
        let gate = gates.arm(Point::ChangeRecorded);
        let task = spawn(&site, op, quill, moss);
        gate.reached().await;
        // Recorded but not committed: neither the change nor the event
        // shows.
        assert_eq!(site.events(topic).await, 0);
        assert_eq!(
            site.is_following(quill, moss).await.body["following"],
            before
        );
        gate.release();
        join(task).await.assert_status(status);
        assert_eq!(site.events(topic).await, 1);
    }
}

#[sqlx::test(migrations = false)]
async fn a_change_that_fails_before_commit_leaves_nothing(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, moss) = (account(1), account(2));

    // The request is dropped after it recorded its change and its event,
    // as when the server's timeout cancels it.
    let gate = gates.arm(Point::ChangeRecorded);
    let task = spawn(&site, Op::Follow, quill, moss);
    gate.reached().await;
    task.abort();
    assert!(task.await.is_err_and(|err| err.is_cancelled()));

    // Once the rollback released the rows, moss can follow quill: nothing
    // of the dropped follow is left.
    site.follow(moss, quill)
        .await
        .assert_status(StatusCode::CREATED);
    let events = site.all_events().await;
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].1["follower"], id(moss));
    assert_eq!(site.counts(quill).await, (0, 1));
    assert_eq!(site.counts(moss).await, (1, 0));
    site.assert_counts_match_rows().await;
}
