//! What the social module answers other modules on their connection: whom
//! an account follows, and who stands behind a block.

mod common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use ws_core::{BlockCheck, FollowGraph};
use ws_protocol::AccountId;
use ws_social::{SocialBlockCheck, SocialGraph};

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

#[sqlx::test(migrations = false)]
async fn a_block_stands_in_both_directions(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let (quill, moss, fern, reed) = (account(1), account(2), account(3), account(4));
    // Quill and moss block each other, fern blocks quill, and reed has
    // a block with fern only.
    for (blocker, blocked) in [(quill, moss), (moss, quill), (fern, quill), (reed, fern)] {
        site.block(blocker, blocked)
            .await
            .assert_status(StatusCode::CREATED);
    }
    let mut conn = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
    let check = SocialBlockCheck::new();
    for (account, others, expected) in [
        (quill, vec![moss, fern, reed], vec![moss, fern]),
        (moss, vec![quill, fern, reed], vec![quill]),
        (fern, vec![quill, moss, reed], vec![quill, reed]),
        (quill, vec![reed], vec![]),
        (quill, vec![], vec![]),
    ] {
        let mut blocked = check
            .blocked_among(&mut conn, &account, &others)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        blocked.sort();
        assert_eq!(blocked, expected, "{account:?} among {others:?}");
        for other in others {
            let stands = check
                .blocked_between(&mut conn, &account, &other)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
            assert_eq!(stands, expected.contains(&other), "{account:?}, {other:?}");
        }
    }
}
