//! Races between an account deletion and the module's writes, and the
//! deletion handler run twice.
//!
//! The deletion is the stand-in of `tests/common`, which takes the locks
//! the identity module takes. A test fixes which side goes first with a
//! test hook or by holding the deletion's transaction open, and proves
//! the other side waits by counting the backends Postgres reports waiting
//! for a lock.

use axum::http::StatusCode;
use sqlx::PgPool;
use std::sync::Arc;
use ws_protocol::AccountId;

use super::common::*;
use super::gated_site;
use crate::env::Env;
use crate::hooks::Point;
use crate::{ManualClock, store};

async fn profiles_of(site: &Site, account: AccountId) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM profiles.profiles WHERE account = $1")
        .bind(&account.as_bytes()[..])
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

/// A put that holds the account's standing commits before the deletion
/// can, so the deletion event comes after the put, and the handler
/// removes what the put wrote.
#[sqlx::test(migrations = false)]
async fn a_put_in_flight_commits_before_the_deletion_and_is_erased(pool: PgPool) {
    let (site, gates) = gated_site(pool.clone()).await;
    let quill = account(1);
    TestStanding::add(&pool, quill).await;
    let gate = gates.arm(Point::AccountLocked);
    let put = {
        let site = site.clone();
        tokio::spawn(async move { site.put_handle(quill, "quill").await })
    };
    gate.reached().await;
    let deletion = {
        let pool = pool.clone();
        tokio::spawn(async move { TestStanding::delete(&pool, quill).await })
    };
    site.wait_for_lock_waiters(1).await;
    gate.release();
    put.await
        .unwrap_or_else(|err| panic!("{err}"))
        .assert_status(StatusCode::CREATED);
    deletion.await.unwrap_or_else(|err| panic!("{err}"));

    site.get("/profiles/quill").await.assert_refused(
        StatusCode::NOT_FOUND,
        "profile_not_found",
        None,
    );
    assert_eq!(profiles_of(&site, quill).await, 1, "not yet erased");
    site.run_outbox().await;
    assert_eq!(profiles_of(&site, quill).await, 0);
    let now = i64::try_from(site.now()).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        site.handle_rows().await,
        [(
            "quill".to_owned(),
            String::new(),
            Some(now + 30 * DAY as i64)
        )]
    );
}

/// A put that reaches the standing while the deletion holds it waits, and
/// is refused once the deletion commits: nothing lands after it.
#[sqlx::test(migrations = false)]
async fn a_put_that_waits_for_the_deletion_is_refused(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = account(1);
    TestStanding::add(&pool, quill).await;
    site.put_handle(quill, "quill")
        .await
        .assert_status(StatusCode::CREATED);
    let id = quill.as_bytes().to_vec();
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
    ws_core::erase_account(&mut deletion, &quill)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let put = {
        let site = site.clone();
        tokio::spawn(async move {
            site.put(
                quill,
                &serde_json::json!({"handle": "quill", "display_name": "Late"}),
            )
            .await
        })
    };
    let delete = {
        let site = site.clone();
        tokio::spawn(async move { site.delete(quill).await })
    };
    site.wait_for_lock_waiters(2).await;
    deletion
        .commit()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    for task in [put, delete] {
        task.await
            .unwrap_or_else(|err| panic!("{err}"))
            .assert_refused(StatusCode::GONE, "account_deleted", None);
    }
    assert_eq!(site.events("profiles.profile_updated").await, 0);
    assert_eq!(site.events("profiles.profile_deleted").await, 0);
    site.run_outbox().await;
    assert_eq!(profiles_of(&site, quill).await, 0);
    site.assert_consistent().await;
}

/// A redelivery of the deletion, as after a crash just after the handler
/// committed, finds nothing to do and changes nothing.
#[sqlx::test(migrations = false)]
async fn the_handler_is_idempotent(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = account(1);
    site.put_handle(quill, "quill")
        .await
        .assert_status(StatusCode::CREATED);
    let env = Env::new(Arc::new(ManualClock::new(T0)));
    store::erase(&pool, &quill, &env)
        .await
        .unwrap_or_else(|err| panic!("{err:?}"));
    let first = site.handle_rows().await;
    assert_eq!(
        first,
        [(
            "quill".to_owned(),
            String::new(),
            Some((T0 + 30 * DAY) as i64)
        )]
    );
    // Later, so a second run would move the hold if it did anything.
    let env = Env::new(Arc::new(ManualClock::new(T0 + DAY)));
    store::erase(&pool, &quill, &env)
        .await
        .unwrap_or_else(|err| panic!("{err:?}"));
    assert_eq!(site.handle_rows().await, first);
    assert_eq!(profiles_of(&site, quill).await, 0);
}
