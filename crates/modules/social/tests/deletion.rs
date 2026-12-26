//! Account deletion and the social section of the account export, through
//! the routes and the outbox. The account standing is the stand-in of
//! `tests/common`.

use crate::common;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};

/// A follows B and C, D and E follow A, and B follows C.
async fn graph(site: &Site) {
    for (follower, followee) in [(1, 2), (1, 3), (4, 1), (5, 1), (2, 3)] {
        site.follow(account(follower), account(followee))
            .await
            .assert_status(StatusCode::CREATED);
    }
}

#[sqlx::test(migrations = false)]
async fn a_deleted_account_s_follows_are_hidden_at_once_and_erased_by_their_handler(
    pool: sqlx::PgPool,
) {
    let site = Site::start(pool.clone()).await;
    graph(&site).await;
    let gone = account(1);
    TestStanding::delete(&pool, gone).await;

    // Hidden from the moment of the deletion, before any handler ran.
    assert_eq!(
        site.followers(account(2), "").await.accounts(),
        Vec::<String>::new()
    );
    assert_eq!(
        site.following(account(4), "").await.accounts(),
        Vec::<String>::new()
    );
    assert_eq!(
        site.is_following(account(4), gone)
            .await
            .assert_status(StatusCode::OK)["following"],
        false
    );
    for reply in [
        site.me(gone).await,
        site.following(gone, "").await,
        site.followers(gone, "").await,
        site.is_following(gone, account(2)).await,
        site.follow(gone, account(6)).await,
        site.unfollow(gone, account(2)).await,
        site.remove(gone, account(4)).await,
        site.follow(account(6), gone).await,
    ] {
        reply.assert_refused(StatusCode::GONE, "account_deleted");
    }
    // Ending a follow with the deleted account changes nothing: the
    // handler does it.
    site.unfollow(account(4), gone)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.remove(account(2), gone)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.events("social.unfollowed").await, 0);
    assert_eq!(site.events("social.follower_removed").await, 0);
    // A count still includes the follow until the handler ran, as the
    // README says.
    assert_eq!(site.counts(account(4)).await, (1, 0));
    assert_eq!(site.rows_naming(gone).await, (4, 1));

    site.run_outbox().await;
    assert_eq!(site.rows_naming(gone).await, (0, 0));
    assert_eq!(site.counts(account(2)).await, (1, 0));
    assert_eq!(site.counts(account(3)).await, (0, 1));
    assert_eq!(site.counts(account(4)).await, (0, 0));
    assert_eq!(site.counts(account(5)).await, (0, 0));
    assert_eq!(
        site.followers(account(3), "").await.accounts(),
        [id(account(2))]
    );
    site.assert_counts_match_rows().await;
    // The handler published nothing, and once the erasure finished, the
    // outbox holds only the event that does not name the deleted account.
    assert_eq!(
        site.all_events().await,
        [(
            "social.followed".to_owned(),
            json!({"follower": id(account(2)), "followee": id(account(3))})
        )]
    );
    let pending: i64 = sqlx::query_scalar("SELECT count(*) FROM ws_core.erasures")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(pending, 0);
}

/// More edges than one batch holds, in both directions: the handler goes
/// on until none is left.
#[sqlx::test(migrations = false)]
async fn the_handler_erases_in_batches(pool: sqlx::PgPool) {
    let site = Site::start(pool.clone()).await;
    let gone = account(1);
    site.fill_following(gone, 150).await;
    site.fill_followers(gone, 1_000, 250).await;
    // One account in both directions.
    site.follow(many(0), gone)
        .await
        .assert_status(StatusCode::CREATED);
    site.follow(account(2), account(3))
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(site.rows_naming(gone).await, (401, 1));
    TestStanding::delete(&pool, gone).await;
    site.run_outbox().await;
    assert_eq!(site.rows_naming(gone).await, (0, 0));
    assert_eq!(site.counts(many(0)).await, (0, 0));
    assert_eq!(site.counts(many(1_249)).await, (0, 0));
    assert_eq!(site.counts(account(3)).await, (0, 1));
    site.assert_counts_match_rows().await;
}

fn accounts_of(records: &[Value], kind: &str) -> Vec<String> {
    records
        .iter()
        .filter(|record| record["kind"] == kind)
        .map(|record| {
            record["data"]["account"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

#[sqlx::test(migrations = false)]
async fn the_export_holds_both_lists_newest_first_without_deleted_accounts(pool: sqlx::PgPool) {
    let site = Site::start(pool.clone()).await;
    graph(&site).await;
    let owner = account(1);
    // Account 6 follows the owner and is followed by it, then is deleted.
    site.follow(owner, account(6))
        .await
        .assert_status(StatusCode::CREATED);
    site.follow(account(6), owner)
        .await
        .assert_status(StatusCode::CREATED);
    TestStanding::delete(&pool, account(6)).await;

    let records = site.export(owner).await;
    assert_eq!(
        records,
        [
            json!({"kind": "following", "data": {"account": id(account(3)), "kind": "person"}}),
            json!({"kind": "following", "data": {"account": id(account(2)), "kind": "person"}}),
            json!({"kind": "follower", "data": {"account": id(account(5))}}),
            json!({"kind": "follower", "data": {"account": id(account(4))}}),
        ]
    );
    assert!(site.export(account(7)).await.is_empty());
}

/// A list of exactly one export page, and one of a page and one more.
#[sqlx::test(migrations = false)]
async fn the_export_reads_every_page(pool: sqlx::PgPool) {
    let site = Site::start(pool.clone()).await;
    site.fill_following(account(1), 100).await;
    site.fill_followers(account(1), 1_000, 101).await;
    let records = site.export(account(1)).await;
    let following = accounts_of(&records, "following");
    let expected: Vec<String> = (0..100).rev().map(|i| id(many(i))).collect();
    assert_eq!(following, expected);
    let followers = accounts_of(&records, "follower");
    let expected: Vec<String> = (1_000..1_101).rev().map(|i| id(many(i))).collect();
    assert_eq!(followers, expected);
    assert_eq!(records.len(), 201);
}

/// More than a page of follows of deleted accounts, newer than three live
/// follows: the first page already holds the live follows and ends the
/// list, and smaller pages are full until the end.
#[sqlx::test(migrations = false)]
async fn pages_are_chosen_from_visible_follows_only(pool: sqlx::PgPool) {
    let site = Site::start(pool.clone()).await;
    let viewer = account(1);
    let live = [account(2), account(3), account(4)];
    for other in live {
        site.follow(viewer, other)
            .await
            .assert_status(StatusCode::CREATED);
    }
    // 130 newer follows, then their accounts are deleted. The erasure
    // handlers have not run, so the edges are still there.
    site.fill_following(viewer, 130).await;
    for n in 0..130 {
        sqlx::query("INSERT INTO test_identity.deleted (account) VALUES ($1)")
            .bind(&many(n).as_bytes()[..])
            .execute(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    let newest_first: Vec<String> = live.iter().rev().map(|other| id(*other)).collect();
    let page = site.following(viewer, "limit=50").await;
    page.assert_status(StatusCode::OK);
    assert_eq!(page.accounts(), newest_first);
    assert_eq!(page.next_cursor(), None);

    let first = site.following(viewer, "limit=2").await;
    assert_eq!(first.accounts(), newest_first[..2]);
    let cursor = first
        .next_cursor()
        .unwrap_or_else(|| panic!("the list goes on"));
    let second = site
        .following(viewer, &format!("limit=2&cursor={cursor}"))
        .await;
    assert_eq!(second.accounts(), newest_first[2..]);
    assert_eq!(second.next_cursor(), None);
    assert_eq!(site.walk(viewer, false, 1).await, newest_first);
}
