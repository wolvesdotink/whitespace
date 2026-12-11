//! Races between writes, the clock reading under the locks, and the
//! outbox inside the transaction.
//!
//! Two kinds of control make operations overlap without sleeps:
//!
//! - Where a test needs one operation to happen before another, it fixes
//!   that order with a test hook (`crate::hooks`): it arms a named point,
//!   waits until an operation reached it and stops there, starts the other
//!   operation, and then releases the first. No test relies on the order
//!   in which Postgres grants a lock to its waiters.
//! - Where a test only needs operations to overlap, it holds a lock in its
//!   own transaction and waits until Postgres reports the operations
//!   waiting for it. The count proves that they wait, not who goes first,
//!   so these tests accept either winner.

use axum::http::StatusCode;
use sqlx::{PgPool, Postgres, Transaction};
use tokio::task::JoinHandle;
use ws_protocol::AccountId;

use super::common::*;
use super::gated_site;
use crate::hooks::Point;
use crate::{HANDLE_CHANGE_INTERVAL_SECS, HOLD_SECS};

fn spawn_put(site: &Site, account: AccountId, handle: &str) -> JoinHandle<Reply> {
    let site = site.clone();
    let handle = handle.to_owned();
    tokio::spawn(async move { site.put_handle(account, &handle).await })
}

fn spawn_put_body(site: &Site, account: AccountId, body: serde_json::Value) -> JoinHandle<Reply> {
    let site = site.clone();
    tokio::spawn(async move { site.put(account, &body).await })
}

async fn join(task: JoinHandle<Reply>) -> Reply {
    task.await.unwrap_or_else(|err| panic!("{err}"))
}

async fn begin(pool: &PgPool) -> Transaction<'static, Postgres> {
    pool.begin().await.unwrap_or_else(|err| panic!("{err}"))
}

async fn exec(
    tx: &mut Transaction<'static, Postgres>,
    sql: &'static str,
    account: Option<AccountId>,
) {
    let mut query = sqlx::query(sql);
    if let Some(account) = account {
        query = query.bind(account.as_bytes().to_vec());
    }
    query
        .execute(&mut **tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}

/// Of two replies, exactly one has `won` and the other is refused with
/// `code`. Returns the index of the winner.
#[track_caller]
fn exactly_one_wins(a: &Reply, b: &Reply, won: StatusCode, code: &str) -> usize {
    let mut statuses = [a.status, b.status];
    statuses.sort();
    let mut expected = [won, StatusCode::CONFLICT];
    expected.sort();
    assert_eq!(statuses, expected, "{a:?} {b:?}");
    let (winner, loser) = if a.status == won { (0, b) } else { (1, a) };
    loser.assert_refused(StatusCode::CONFLICT, code, Some("/handle"));
    winner
}

async fn owner_of(site: &Site, handle: &str) -> Option<String> {
    site.handle_rows()
        .await
        .into_iter()
        .find(|(h, _, until)| h == handle && until.is_none())
        .map(|(_, account, _)| account)
}

#[sqlx::test(migrations = false)]
async fn two_accounts_take_a_new_handle_at_once_and_exactly_one_wins(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let (quill, moss, wren) = (account(1), account(2), account(3));

    // A third account's insert of the handle, not yet committed: both
    // writes wait for it at their own insert.
    let mut lock = begin(&pool).await;
    exec(
        &mut lock,
        "INSERT INTO profiles.accounts (account) VALUES ($1)",
        Some(wren),
    )
    .await;
    exec(
        &mut lock,
        "INSERT INTO profiles.handles (handle, account) VALUES ('contested', $1)",
        Some(wren),
    )
    .await;
    let a = spawn_put(&site, quill, "contested");
    let b = spawn_put(&site, moss, "contested");
    site.wait_for_lock_waiters(2).await;
    lock.rollback().await.unwrap_or_else(|err| panic!("{err}"));

    let (a, b) = (join(a).await, join(b).await);
    let winner = exactly_one_wins(&a, &b, StatusCode::CREATED, "handle_taken");
    let expected = [quill, moss][winner];
    assert_eq!(
        owner_of(&site, "contested").await,
        Some(hex(expected.as_bytes()))
    );
    assert_eq!(site.events("profiles.profile_created").await, 1);
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn a_new_handle_taken_first_is_taken_for_the_second(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let gate = gates.arm(Point::ChangeRecorded);
    let first = spawn_put(&site, account(1), "contested");
    gate.reached().await;
    // The first holds the inserted row. The second waits for it.
    let second = spawn_put(&site, account(2), "contested");
    site.wait_for_lock_waiters(1).await;
    gate.release();
    join(first).await.assert_status(StatusCode::CREATED);
    join(second)
        .await
        .assert_refused(StatusCode::CONFLICT, "handle_taken", Some("/handle"));
    site.assert_consistent().await;
}

/// Wren takes `edge.fern` and renames at T0, so `edge.fern` is held until
/// T0 + 30 days. The clock then stands exactly at that edge.
async fn hold_ends_now(site: &Site) {
    site.put_handle(account(3), "edge.fern")
        .await
        .assert_status(StatusCode::CREATED);
    site.put_handle(account(3), "wren.fern")
        .await
        .assert_status(StatusCode::OK);
    site.clock.set(T0 + HOLD_SECS);
}

#[sqlx::test(migrations = false)]
async fn two_accounts_take_a_handle_whose_hold_just_ended_and_exactly_one_wins(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    hold_ends_now(&site).await;
    let (quill, moss) = (account(1), account(2));

    let mut lock = begin(&pool).await;
    exec(
        &mut lock,
        "SELECT 1 FROM profiles.handles WHERE handle = 'edge.fern' FOR UPDATE",
        None,
    )
    .await;
    let a = spawn_put(&site, quill, "edge.fern");
    let b = spawn_put(&site, moss, "edge.fern");
    site.wait_for_lock_waiters(2).await;
    lock.commit().await.unwrap_or_else(|err| panic!("{err}"));

    let (a, b) = (join(a).await, join(b).await);
    let winner = exactly_one_wins(&a, &b, StatusCode::CREATED, "handle_taken");
    let expected = [quill, moss][winner];
    assert_eq!(
        owner_of(&site, "edge.fern").await,
        Some(hex(expected.as_bytes()))
    );
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn a_hold_taken_over_first_is_taken_for_the_second(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    hold_ends_now(&site).await;
    let gate = gates.arm(Point::ChangeRecorded);
    let first = spawn_put(&site, account(1), "edge.fern");
    gate.reached().await;
    let second = spawn_put(&site, account(2), "edge.fern");
    site.wait_for_lock_waiters(1).await;
    gate.release();
    join(first).await.assert_status(StatusCode::CREATED);
    join(second)
        .await
        .assert_refused(StatusCode::CONFLICT, "handle_taken", Some("/handle"));
    // The former owner lost its hold.
    assert_eq!(
        site.own(account(3)).await.body["held_handles"],
        serde_json::json!([])
    );
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn one_account_sending_two_changes_at_once_gets_exactly_one(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = account(1);
    site.put_handle(quill, "first.fern")
        .await
        .assert_status(StatusCode::CREATED);

    let mut lock = begin(&pool).await;
    exec(
        &mut lock,
        "SELECT 1 FROM profiles.accounts WHERE account = $1 FOR UPDATE",
        Some(quill),
    )
    .await;
    let a = spawn_put(&site, quill, "second.fern");
    let b = spawn_put(&site, quill, "third.fern");
    site.wait_for_lock_waiters(2).await;
    lock.commit().await.unwrap_or_else(|err| panic!("{err}"));

    let (a, b) = (join(a).await, join(b).await);
    let winner = exactly_one_wins(&a, &b, StatusCode::OK, "handle_change_too_soon");
    let expected = ["second.fern", "third.fern"][winner];
    assert_eq!(site.own(quill).await.body["handle"], expected);
    // Only the winner's handle and the held first one exist.
    let handles: Vec<String> = site.handle_rows().await.into_iter().map(|r| r.0).collect();
    let mut want = vec!["first.fern".to_owned(), expected.to_owned()];
    want.sort();
    assert_eq!(handles, want);
    assert_eq!(site.events("profiles.profile_updated").await, 1);
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn a_change_that_waits_for_another_sees_it(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = account(1);
    site.put_handle(quill, "first.fern")
        .await
        .assert_status(StatusCode::CREATED);
    let gate = gates.arm(Point::ChangeRecorded);
    let first = spawn_put(&site, quill, "second.fern");
    gate.reached().await;
    // The first holds the account's lock. The second waits for it, and
    // then reads the first's change.
    let second = spawn_put(&site, quill, "third.fern");
    site.wait_for_lock_waiters(1).await;
    gate.release();
    join(first).await.assert_status(StatusCode::OK);
    join(second).await.assert_refused(
        StatusCode::CONFLICT,
        "handle_change_too_soon",
        Some("/handle"),
    );
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn two_creations_of_one_account_become_a_creation_and_a_change(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = account(1);
    let mut lock = begin(&pool).await;
    exec(
        &mut lock,
        "INSERT INTO profiles.accounts (account) VALUES ($1)",
        Some(quill),
    )
    .await;
    let a = spawn_put(&site, quill, "one.fern");
    let b = spawn_put(&site, quill, "two.fern");
    site.wait_for_lock_waiters(2).await;
    lock.rollback().await.unwrap_or_else(|err| panic!("{err}"));

    let (a, b) = (join(a).await, join(b).await);
    let mut statuses = [a.status, b.status];
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::OK, StatusCode::CREATED],
        "{a:?} {b:?}"
    );
    let (created, changed) = if a.status == StatusCode::CREATED {
        (a, b)
    } else {
        (b, a)
    };
    // The second saw the first's profile, so its handle is a change and
    // the first's handle is held.
    assert_eq!(
        changed.body["held_handles"][0]["handle"],
        created.body["handle"]
    );
    assert_eq!(site.events("profiles.profile_created").await, 1);
    assert_eq!(site.events("profiles.profile_updated").await, 1);
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn two_accounts_swapping_handles_wait_in_one_order_and_never_deadlock(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let (quill, moss) = (account(1), account(2));
    site.put_handle(quill, "swap.a")
        .await
        .assert_status(StatusCode::CREATED);
    site.put_handle(moss, "swap.b")
        .await
        .assert_status(StatusCode::CREATED);

    let mut lock = begin(&pool).await;
    exec(
        &mut lock,
        "SELECT 1 FROM profiles.handles WHERE handle IN ('swap.a', 'swap.b') FOR UPDATE",
        None,
    )
    .await;
    let a = spawn_put(&site, quill, "swap.b");
    let b = spawn_put(&site, moss, "swap.a");
    site.wait_for_lock_waiters(2).await;
    lock.commit().await.unwrap_or_else(|err| panic!("{err}"));

    // Each finds the other's handle in use. A deadlock would have ended
    // one of them with 503.
    for reply in [join(a).await, join(b).await] {
        reply.assert_refused(StatusCode::CONFLICT, "handle_taken", Some("/handle"));
    }
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn the_clock_is_read_after_the_locks_are_held(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    hold_ends_now(&site).await;
    // One second before the edge, the handle is held.
    site.clock.set(T0 + HOLD_SECS - 1);
    let gate = gates.arm(Point::AccountLocked);
    let write = spawn_put(&site, account(1), "edge.fern");
    gate.reached().await;
    // The time passes the edge while the write holds the account's lock.
    // It decides with a reading taken after its locks, so it sees the
    // later time.
    site.clock.set(T0 + HOLD_SECS);
    gate.release();
    join(write).await.assert_status(StatusCode::CREATED);
}

/// Locks the clock row in a transaction of the test and stores `value`
/// there, as a writer that took that reading and has not committed yet.
async fn hold_clock_row(pool: &PgPool, value: u64) -> Transaction<'static, Postgres> {
    let mut tx = begin(pool).await;
    sqlx::query("UPDATE profiles.clock SET value = $1")
        .bind(i64::try_from(value).unwrap_or_else(|err| panic!("{err}")))
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx
}

#[sqlx::test(migrations = false)]
async fn a_claim_that_waits_for_the_clock_row_reads_the_time_after_the_wait(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    hold_ends_now(&site).await;
    let end = T0 + HOLD_SECS;
    // Another writer holds the clock row with a reading two seconds before
    // the hold ends. The claim starts one second before the end and waits
    // for the clock row.
    let lock = hold_clock_row(&pool, end - 2).await;
    site.clock.set(end - 1);
    let claim = spawn_put(&site, account(1), "edge.fern");
    site.wait_for_lock_waiters(1).await;
    // The hold ends during the wait. The claim samples the time once it
    // holds the clock row, so it sees the end.
    site.clock.set(end);
    lock.commit().await.unwrap_or_else(|err| panic!("{err}"));
    join(claim).await.assert_status(StatusCode::CREATED);
    assert_eq!(
        owner_of(&site, "edge.fern").await,
        Some(hex(account(1).as_bytes()))
    );
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn a_change_that_waits_for_the_clock_row_reads_the_time_after_the_wait(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = account(1);
    site.put_handle(quill, "first.fern")
        .await
        .assert_status(StatusCode::CREATED);
    site.put_handle(quill, "second.fern")
        .await
        .assert_status(StatusCode::OK);
    let next = T0 + HANDLE_CHANGE_INTERVAL_SECS;
    let lock = hold_clock_row(&pool, next - 2).await;
    site.clock.set(next - 1);
    let change = spawn_put(&site, quill, "third.fern");
    site.wait_for_lock_waiters(1).await;
    // The 14 days end during the wait.
    site.clock.set(next);
    lock.commit().await.unwrap_or_else(|err| panic!("{err}"));
    join(change).await.assert_status(StatusCode::OK);
    assert_eq!(site.own(quill).await.body["handle"], "third.fern");
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn a_put_answers_with_the_reading_it_decided_with(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = account(1);
    site.put_handle(quill, "first.fern")
        .await
        .assert_status(StatusCode::CREATED);
    site.put_handle(quill, "second.fern")
        .await
        .assert_status(StatusCode::OK);
    let next = T0 + HANDLE_CHANGE_INTERVAL_SECS;
    let end = T0 + HOLD_SECS;

    // One second before the 14 days end, quill changes its display name.
    // The time passes the end after the write read the clock.
    site.clock.set(next - 1);
    let gate = gates.arm(Point::ClockRead);
    let write = spawn_put_body(
        &site,
        quill,
        serde_json::json!({"handle": "second.fern", "display_name": "Quill Moss"}),
    );
    gate.reached().await;
    site.clock.set(next);
    gate.release();
    let reply = join(write).await;
    // The answer shows the limit as the write saw it.
    assert_eq!(
        reply.assert_status(StatusCode::OK)["next_handle_change_at"],
        next
    );
    // The system time goes back. The stored clock agrees with the answer:
    // the handle cannot change yet.
    site.clock.set(next - 1);
    let refused = site.put_handle(quill, "third.fern").await;
    refused.assert_refused(
        StatusCode::CONFLICT,
        "handle_change_too_soon",
        Some("/handle"),
    );

    // The same for the hold on first.fern.
    site.clock.set(end - 1);
    let gate = gates.arm(Point::ClockRead);
    let write = spawn_put_body(
        &site,
        quill,
        serde_json::json!({"handle": "second.fern", "display_name": "Quill Lark"}),
    );
    gate.reached().await;
    site.clock.set(end);
    gate.release();
    let reply = join(write).await;
    assert_eq!(
        reply.assert_status(StatusCode::OK)["held_handles"],
        serde_json::json!([{"handle": "first.fern", "held_until": end}])
    );
    site.clock.set(end - 1);
    site.put_handle(account(2), "first.fern")
        .await
        .assert_refused(StatusCode::CONFLICT, "handle_held", Some("/handle"));
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn a_cleanup_skips_the_row_of_a_handle_a_claim_found(pool: PgPool) {
    let (site, gates) = gated_site(pool.clone()).await;
    hold_ends_now(&site).await;
    // The stored clock passes the end of the hold on edge.fern, and no
    // write has cleaned up since.
    sqlx::query("UPDATE profiles.clock SET value = $1")
        .bind(i64::try_from(T0 + HOLD_SECS).unwrap_or_else(|err| panic!("{err}")))
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    // Quill's insert finds the ended hold's row, and quill stops before it
    // locks the row.
    let gate = gates.arm(Point::ClaimConflicted);
    let claim = spawn_put(&site, account(1), "edge.fern");
    gate.reached().await;
    // Moss's write cleans up now. Quill holds the handle's lock, so the
    // cleanup skips the row, and moss does not wait for quill.
    site.put_handle(account(2), "moss.fern")
        .await
        .assert_status(StatusCode::CREATED);
    assert!(
        site.handle_rows()
            .await
            .iter()
            .any(|(handle, _, _)| handle == "edge.fern"),
        "the cleanup deleted a row a claim had found"
    );
    gate.release();
    join(claim).await.assert_status(StatusCode::CREATED);
    assert_eq!(
        owner_of(&site, "edge.fern").await,
        Some(hex(account(1).as_bytes()))
    );
    site.assert_consistent().await;
}

/// How a paused transaction holds the first batch of ended holds.
#[derive(Clone, Copy)]
enum Held {
    /// Their rows and their handle locks, as a write that deletes them in
    /// its cleanup and has not ended yet.
    RowsAndHandles,
    /// Their handle locks only, as writes that have not locked the rows
    /// yet.
    Handles,
}

/// 101 ended holds of a third account, a paused transaction that holds
/// the first 100 as `held` says, and then a write by another account. The
/// write must not wait, and its cleanup must delete the 101st row.
async fn cleanup_behind_a_locked_batch(pool: PgPool, held: Held) {
    let site = Site::start(pool.clone()).await;
    let owner = account(9);
    let ended = |i: usize| format!("ended.{i:03}");
    let until = i64::try_from(T0).unwrap_or_else(|err| panic!("{err}"));
    let mut setup = begin(&pool).await;
    exec(
        &mut setup,
        "INSERT INTO profiles.accounts (account) VALUES ($1)",
        Some(owner),
    )
    .await;
    for i in 0..=100 {
        sqlx::query(
            "INSERT INTO profiles.handles (handle, account, held_until) VALUES ($1, $2, $3)",
        )
        .bind(ended(i))
        .bind(owner.as_bytes().to_vec())
        .bind(until)
        .execute(&mut *setup)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }
    sqlx::query("UPDATE profiles.clock SET value = $1")
        .bind(until)
        .execute(&mut *setup)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    setup.commit().await.unwrap_or_else(|err| panic!("{err}"));

    // The paused transaction: the first 100 in the order of the cleanup.
    let first: Vec<String> = (0..100).map(ended).collect();
    let mut paused = begin(&pool).await;
    if matches!(held, Held::RowsAndHandles) {
        let locked: Vec<String> = sqlx::query_scalar(
            "SELECT handle FROM profiles.handles WHERE handle = ANY($1) FOR UPDATE",
        )
        .bind(&first)
        .fetch_all(&mut *paused)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(locked.len(), 100);
    }
    for handle in &first {
        sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
            .bind(crate::store::HANDLE_LOCK_CLASS)
            .bind(crate::store::handle_key(handle))
            .execute(&mut *paused)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    let write = tokio::time::timeout(WAIT_LIMIT, site.put_handle(account(1), "quill.fern"))
        .await
        .unwrap_or_else(|_| panic!("the write waited for the paused transaction"));
    write.assert_status(StatusCode::CREATED);
    let rows: Vec<String> = site
        .handle_rows()
        .await
        .into_iter()
        .map(|(handle, _, _)| handle)
        .collect();
    assert!(
        !rows.contains(&ended(100)),
        "the cleanup never reached the row behind the locked batch"
    );
    for handle in &first {
        assert!(rows.contains(handle), "{handle}");
    }
    paused
        .rollback()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn a_cleanup_reaches_past_rows_another_cleanup_is_deleting(pool: PgPool) {
    cleanup_behind_a_locked_batch(pool, Held::RowsAndHandles).await;
}

#[sqlx::test(migrations = false)]
async fn a_cleanup_pages_past_handles_other_writes_hold(pool: PgPool) {
    cleanup_behind_a_locked_batch(pool, Held::Handles).await;
}

#[sqlx::test(migrations = false)]
async fn accounts_cycling_one_handle_never_get_a_server_error(pool: PgPool) {
    let site = Site::start(pool).await;
    // Four accounts take `cycled` in turn. The one that gets it deletes its
    // profile, which holds the handle, and moves the clock past the hold,
    // so the hold has ended for everyone's next try.
    let cyclers = (1..=4u8).map(|seed| {
        let site = site.clone();
        tokio::spawn(async move {
            let me = account(seed);
            let mut statuses = Vec::new();
            for _ in 0..15 {
                let reply = site.put_handle(me, "cycled").await;
                statuses.push(reply.status);
                if reply.status.is_success() {
                    statuses.push(site.delete(me).await.status);
                    site.clock.advance(HOLD_SECS);
                }
            }
            statuses
        })
    });
    // Two more accounts keep writing other handles, and each of their
    // writes cleans up ended holds, `cycled` among them.
    let cleaners = (5..=6u8).map(|seed| {
        let site = site.clone();
        tokio::spawn(async move {
            let me = account(seed);
            let mut statuses = Vec::new();
            for round in 0..30 {
                let body = serde_json::json!({
                    "handle": format!("cleaner.{seed}"),
                    "display_name": format!("Cleaner {round}"),
                });
                statuses.push(site.put(me, &body).await.status);
            }
            statuses
        })
    });
    let tasks: Vec<JoinHandle<Vec<StatusCode>>> = cyclers.chain(cleaners).collect();
    let mut taken = 0;
    for task in tasks {
        let statuses = task.await.unwrap_or_else(|err| panic!("{err}"));
        for status in statuses {
            assert!(
                status.is_success() || status == StatusCode::CONFLICT,
                "{status}"
            );
            taken += usize::from(status == StatusCode::CREATED);
        }
    }
    assert!(taken > 2, "only {taken} creations");
    site.assert_consistent().await;
}

fn spawn_delete(site: &Site, account: AccountId) -> JoinHandle<Reply> {
    let site = site.clone();
    tokio::spawn(async move { site.delete(account).await })
}

/// The rows of the handles table as (handle, held until), for one account.
async fn rows_of(site: &Site, account: AccountId) -> Vec<(String, Option<i64>)> {
    let id = hex(account.as_bytes());
    site.handle_rows()
        .await
        .into_iter()
        .filter(|(_, owner, _)| *owner == id)
        .map(|(handle, _, until)| (handle, until))
        .collect()
}

/// Asserts that no public route shows a profile of `account`.
async fn assert_no_public_profile(site: &Site, account: AccountId, handles: &[&str]) {
    let path = format!("/profiles/by-account/{}", hex(account.as_bytes()));
    site.get(&path)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "profile_not_found", None);
    for handle in handles {
        site.get(&format!("/profiles/{handle}"))
            .await
            .assert_refused(StatusCode::NOT_FOUND, "profile_not_found", None);
    }
}

#[sqlx::test(migrations = false)]
async fn a_delete_that_waits_for_a_rename_deletes_the_renamed_profile(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = account(1);
    site.put_handle(quill, "first.fern")
        .await
        .assert_status(StatusCode::CREATED);
    site.clock.set(T0 + 10);

    let gate = gates.arm(Point::ChangeRecorded);
    let rename = spawn_put(&site, quill, "second.fern");
    gate.reached().await;
    // The rename holds the account's lock. The delete waits for it.
    let delete = spawn_delete(&site, quill);
    site.wait_for_lock_waiters(1).await;
    gate.release();
    join(rename).await.assert_status(StatusCode::OK);
    join(delete).await.assert_status(StatusCode::NO_CONTENT);

    // The delete saw the rename: it held the new handle, and the hold on
    // the old one stays.
    let until = i64::try_from(T0 + 10 + HOLD_SECS).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        rows_of(&site, quill).await,
        [
            ("first.fern".to_owned(), Some(until)),
            ("second.fern".to_owned(), Some(until)),
        ]
    );
    assert_no_public_profile(&site, quill, &["first.fern", "second.fern"]).await;
    site.own(quill)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "profile_not_found", None);
    assert_eq!(site.events("profiles.profile_updated").await, 1);
    assert_eq!(site.events("profiles.profile_deleted").await, 1);
    // Neither handle is free for another account.
    for handle in ["first.fern", "second.fern"] {
        site.put_handle(account(2), handle).await.assert_refused(
            StatusCode::CONFLICT,
            "handle_held",
            Some("/handle"),
        );
    }
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn a_rename_that_waits_for_a_delete_creates_the_profile_again(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = account(1);
    site.put_handle(quill, "first.fern")
        .await
        .assert_status(StatusCode::CREATED);
    site.clock.set(T0 + 10);

    let gate = gates.arm(Point::ChangeRecorded);
    let delete = spawn_delete(&site, quill);
    gate.reached().await;
    // The delete holds the account's lock. The rename waits for it.
    let rename = spawn_put(&site, quill, "second.fern");
    site.wait_for_lock_waiters(1).await;
    gate.release();
    join(delete).await.assert_status(StatusCode::NO_CONTENT);

    // The rename finds no profile, so it creates one. Creating a profile
    // again is a handle change. The first handle was not one, so the 14
    // days do not stop it, but they start now.
    let reply = join(rename).await;
    let own = reply.assert_status(StatusCode::CREATED);
    assert_eq!(own["handle"], "second.fern");
    assert_eq!(
        own["next_handle_change_at"],
        T0 + 10 + HANDLE_CHANGE_INTERVAL_SECS
    );
    assert_eq!(
        own["held_handles"],
        serde_json::json!([{"handle": "first.fern", "held_until": T0 + 10 + HOLD_SECS}])
    );
    site.get("/profiles/second.fern")
        .await
        .assert_status(StatusCode::OK);
    site.get("/profiles/first.fern").await.assert_refused(
        StatusCode::NOT_FOUND,
        "profile_not_found",
        None,
    );
    assert_eq!(site.events("profiles.profile_deleted").await, 1);
    assert_eq!(site.events("profiles.profile_created").await, 2);
    assert_eq!(site.events("profiles.profile_updated").await, 0);
    site.put_handle(quill, "third.fern").await.assert_refused(
        StatusCode::CONFLICT,
        "handle_change_too_soon",
        Some("/handle"),
    );
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn a_change_and_its_event_commit_together(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = account(1);

    let gate = gates.arm(Point::ChangeRecorded);
    let write = spawn_put(&site, quill, "quill.fern");
    gate.reached().await;
    // Recorded but not committed: neither the profile nor the event shows.
    assert_eq!(site.events("profiles.profile_created").await, 0);
    site.get("/profiles/quill.fern").await.assert_refused(
        StatusCode::NOT_FOUND,
        "profile_not_found",
        None,
    );
    gate.release();
    join(write).await.assert_status(StatusCode::CREATED);
    assert_eq!(site.events("profiles.profile_created").await, 1);
    site.get("/profiles/quill.fern")
        .await
        .assert_status(StatusCode::OK);

    let gate = gates.arm(Point::ChangeRecorded);
    let delete = {
        let site = site.clone();
        tokio::spawn(async move { site.delete(quill).await })
    };
    gate.reached().await;
    assert_eq!(site.events("profiles.profile_deleted").await, 0);
    site.get("/profiles/quill.fern")
        .await
        .assert_status(StatusCode::OK);
    gate.release();
    join(delete).await.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.events("profiles.profile_deleted").await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_change_that_fails_before_commit_leaves_nothing(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = account(1);

    // The request is dropped after it recorded its change and its event,
    // as when the server's timeout cancels it.
    let gate = gates.arm(Point::ChangeRecorded);
    let write = spawn_put(&site, quill, "quill.fern");
    gate.reached().await;
    write.abort();
    assert!(write.await.is_err_and(|err| err.is_cancelled()));

    // The handle is free: another account takes it once the rollback
    // released its row.
    site.put_handle(account(2), "quill.fern")
        .await
        .assert_status(StatusCode::CREATED);
    let events = site.all_events().await;
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].1["account"], hex(account(2).as_bytes()));
    site.own(quill)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "profile_not_found", None);
    site.assert_consistent().await;
}
