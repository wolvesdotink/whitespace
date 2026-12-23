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

/// A follow in flight commits before its project can end, and goes with it,
/// as does a block of the project's id. Nobody follows it afterwards.
#[sqlx::test(migrations = false)]
async fn no_follow_outlives_its_project(pool: PgPool) {
    let (site, gates) = gated_site(pool.clone()).await;
    let (follower, blocker) = (account(1), account(2));
    TestPages::publish(&pool, true).await;
    let blocked = site.block(blocker, PROJECT).await;
    blocked.assert_status(StatusCode::CREATED);
    let gate = gates.arm(Point::AccountsLocked);
    let follow = {
        let site = site.clone();
        tokio::spawn(async move { site.follow(follower, PROJECT).await })
    };
    gate.reached().await;
    let end = {
        let pool = pool.clone();
        // As the projects module deletes one.
        tokio::spawn(async move {
            let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
            sqlx::query("DELETE FROM test_pages.pages WHERE page = $1")
                .bind(&PROJECT.as_bytes()[..])
                .execute(&mut *tx)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
            let project = id(PROJECT);
            let event = serde_json::json!({ "project": project });
            let event: ws_core::ProjectDeleted = serde_json::from_value(event).unwrap();
            ws_core::publish(&mut tx, &event)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
            tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
        })
    };
    site.wait_for_lock_waiters(1).await;
    gate.release();
    let followed = follow.await.unwrap_or_else(|err| panic!("{err}"));
    followed.assert_status(StatusCode::CREATED);
    end.await.unwrap_or_else(|err| panic!("{err}"));

    // The hub shows it to nobody, also before its handler ran.
    assert_eq!(site.counts(follower).await, (0, 0));
    let refused = site.follow(follower, PROJECT).await;
    refused.assert_refused(StatusCode::NOT_FOUND, "page_not_found");
    site.run_outbox().await;
    assert_eq!(site.rows_naming(PROJECT).await, (0, 0));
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

/// Two deleted accounts that block each other, erased at once: both
/// erasures lock both account rows in ascending order, so the second
/// waits and neither deadlocks.
#[sqlx::test(migrations = false)]
async fn two_erasures_of_accounts_that_block_each_other(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let (a, b) = (account(1), account(2));
    site.block(a, b).await.assert_status(StatusCode::CREATED);
    site.block(b, a).await.assert_status(StatusCode::CREATED);
    let gates = Arc::new(Gates::default());
    let env = Env::default().with_hooks(gates.clone());
    let gate = gates.arm(Point::ErasureLocked);
    let spawn = |account: AccountId| {
        let pool = pool.clone();
        let env = env.clone();
        tokio::spawn(async move { store::erase_blocks(&pool, &account, &env).await })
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
    assert_eq!(site.block_rows_naming(a).await, 0);
    assert_eq!(site.block_rows_naming(b).await, 0);
    site.assert_counts_match_rows().await;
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

/// One batch of the erasure reads a bounded number of edges, whatever the
/// degree of the deleted account and however many unrelated edges the
/// table holds: the plan reads each side through an index that starts
/// with the account and stops after the batch.
#[sqlx::test(migrations = false)]
async fn an_erasure_batch_reads_a_bounded_number_of_edges(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let _ = &site;
    // Account 1 follows 300 accounts and is followed by 3000. 30000 more
    // edges join other accounts. The ids are 16-byte big-endian numbers.
    sqlx::query(
        "INSERT INTO social.accounts (account, following_issued, follower_issued)
         SELECT decode(lpad(to_hex(n), 32, '0'), 'hex'), 1000000, 1000000
         FROM generate_series(1, 40000) AS n",
    )
    .execute(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query(
        "INSERT INTO social.follows (follower, followee, following_position, follower_position)
         SELECT decode(lpad(to_hex(a), 32, '0'), 'hex'), decode(lpad(to_hex(b), 32, '0'), 'hex'),
                row_number() OVER (PARTITION BY a ORDER BY b),
                row_number() OVER (PARTITION BY b ORDER BY a)
         FROM (
             SELECT 1 AS a, n AS b FROM generate_series(2, 301) AS n
             UNION ALL SELECT n, 1 FROM generate_series(1001, 4000) AS n
             UNION ALL SELECT n, n + 1 FROM generate_series(5000, 34999) AS n
         ) AS edges",
    )
    .execute(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("ANALYZE social.follows")
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    let mut me = [0u8; 16];
    me[15] = 1;
    let plan: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "EXPLAIN (ANALYZE, COSTS OFF, TIMING OFF, SUMMARY OFF) {}",
        store::ERASE_ENDS
    )))
    .bind(&me[..])
    .bind(store::ERASE_BATCH)
    .fetch_all(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let text = plan.join("\n");

    // Both sides read through an index that starts with the account.
    assert!(
        text.contains("using follows_by_followee_follower on follows"),
        "{text}"
    );
    assert!(text.contains("using follows_pkey on follows"), "{text}");
    // Nothing is read and thrown away, and no scan of follows returns more
    // rows than a batch.
    assert!(!text.contains("Rows Removed by Filter"), "{text}");
    assert!(!text.contains("Seq Scan"), "{text}");
    for line in text.lines().filter(|line| line.contains(" on follows")) {
        let rows = actual(line, "rows=") * actual(line, "loops=");
        assert!(
            rows <= f64::from(u32::try_from(store::ERASE_BATCH).unwrap_or(0)),
            "{line}\n{text}"
        );
    }
}

/// The number after `key` in a line of a plan, such as `rows=100.00`.
fn actual(line: &str, key: &str) -> f64 {
    let from = line
        .rfind(key)
        .unwrap_or_else(|| panic!("no {key} in {line}"))
        + key.len();
    line[from..]
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .next()
        .and_then(|number| number.parse().ok())
        .unwrap_or_else(|| panic!("no number after {key} in {line}"))
}
