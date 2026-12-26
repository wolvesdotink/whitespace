//! What the social module answers other modules on their connection: whom
//! an account follows, the band of its followers, and who stands behind a
//! block.

use crate::common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use ws_core::{BlockCheck, FollowGraph, FollowerBand};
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

/// Whoever adds and removes followers of their own must not read the number of
/// an account off the moment its band changes.
#[sqlx::test(migrations = false)]
async fn a_band_begins_up_to_a_tenth_above_its_round_number_and_stays_there(pool: PgPool) {
    let _site = Site::start(pool.clone()).await;
    let mut conn = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
    let accounts: Vec<AccountId> = (1..=40).map(account).collect();
    let ids: Vec<&[u8]> = accounts.iter().map(|a| &a.as_bytes()[..]).collect();
    // Nobody follows an account without a row.
    let graph = SocialGraph::new();
    let none = graph.follower_bands(&mut conn, &accounts);
    assert_eq!(none.await.unwrap(), [FollowerBand::Under1000; 40]);
    let mut bands = async |followers: i64| {
        sqlx::query(
            "INSERT INTO social.accounts (account, follower_count, follower_issued)
             SELECT account, $2, $2 FROM unnest($1::bytea[]) account
             ON CONFLICT (account) DO UPDATE SET follower_count = $2, follower_issued = $2",
        )
        .bind(&ids)
        .bind(followers)
        .execute(&mut *conn)
        .await
        .unwrap();
        let graph = SocialGraph::new();
        let bands = graph.follower_bands(&mut conn, &accounts).await.unwrap();
        // Each band stands where its account does.
        let half = graph.follower_bands(&mut conn, &accounts[..20]);
        assert_eq!(half.await.unwrap(), bands[..20]);
        bands
    };
    for (round, steps) in (3..).zip(FollowerBand::ALL.windows(2)) {
        let round = 10_i64.pow(round);
        assert_eq!(bands(round - 1).await, [steps[0]; 40], "{round}");
        assert_eq!(bands(round * 11 / 10).await, [steps[1]; 40], "{round}");
    }
    // In between it is the account that decides, at each read alike.
    let between = bands(1_050).await;
    assert!(between.contains(&FollowerBand::Under1000));
    assert!(between.contains(&FollowerBand::From1000));
    assert_eq!(bands(1_050).await, between);
}
