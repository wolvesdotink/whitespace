//! The social module's `FollowGraph`: whom an account follows, read on
//! another module's connection.

mod common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use ws_core::FollowGraph;
use ws_protocol::AccountId;
use ws_social::SocialGraph;

async fn following(pool: &PgPool, account: AccountId) -> Vec<AccountId> {
    let mut conn = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
    let mut accounts = SocialGraph::new()
        .following(&mut conn, &account)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    accounts.sort();
    accounts
}

#[sqlx::test(migrations = false)]
async fn answers_with_the_accounts_one_account_follows(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let (quill, moss, fern, reed) = (account(1), account(2), account(3), account(4));
    assert!(following(&pool, quill).await.is_empty());

    for followee in [moss, fern, reed] {
        site.follow(quill, followee)
            .await
            .assert_status(StatusCode::CREATED);
    }
    site.follow(moss, quill)
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(following(&pool, quill).await, [moss, fern, reed]);
    assert_eq!(following(&pool, moss).await, [quill]);

    site.unfollow(quill, fern)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.remove(reed, quill)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(following(&pool, quill).await, [moss]);
    assert!(following(&pool, fern).await.is_empty());
}
