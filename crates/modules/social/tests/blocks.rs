//! Tests for the block routes: blocking, the effect on the graph, the
//! list, lifting, convergence, deletion and export.

mod common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;

#[sqlx::test(migrations = false)]
async fn a_block_ends_both_follows_and_moves_the_counts(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss) = (account(1), account(2));
    site.follow(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);
    site.follow(moss, quill)
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(site.counts(quill).await, (1, 1));
    assert_eq!(site.counts(moss).await, (1, 1));

    let reply = site.block(quill, moss).await;
    assert_eq!(reply.status, StatusCode::CREATED);
    assert_eq!(reply.body["account"], id(moss));
    assert_eq!(reply.body["blocked"], true);
    assert!(reply.header("location").is_some());
    assert_eq!(reply.header("cache-control"), Some("no-store"));

    assert_eq!(site.counts(quill).await, (0, 0));
    assert_eq!(site.counts(moss).await, (0, 0));
    assert!(site.walk(quill, false, 50).await.is_empty());
    assert!(site.walk(quill, true, 50).await.is_empty());
    assert!(site.walk(moss, false, 50).await.is_empty());
    assert!(site.walk(moss, true, 50).await.is_empty());
    site.assert_counts_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn a_person_can_block_an_organisation_and_not_follow_it(pool: PgPool) {
    let site = Site::start(pool).await;
    TestStanding::add(&site.pool, ORGANISATION).await;
    let followed = site.follow(account(1), ORGANISATION).await;
    followed.assert_refused(StatusCode::CONFLICT, "follow_not_allowed");
    let blocked = site.block(account(1), ORGANISATION).await;
    blocked.assert_status(StatusCode::CREATED);
}

#[sqlx::test(migrations = false)]
async fn the_blocked_account_cannot_follow_the_blocker(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss) = (account(1), account(2));
    site.block(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);

    // Moss tries to follow quill: refused with a neutral code.
    let reply = site.follow(moss, quill).await;
    reply.assert_refused(StatusCode::CONFLICT, "follow_not_allowed");

    // Quill cannot follow moss either while the block stands.
    let reply = site.follow(quill, moss).await;
    reply.assert_refused(StatusCode::CONFLICT, "follow_not_allowed");

    // Moss does not learn more than that the follow was refused.
    let reply = site.is_following(moss, quill).await;
    assert_eq!(reply.body["following"], false);
}

#[sqlx::test(migrations = false)]
async fn the_blockers_list_has_the_blocked_account(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss, fern) = (account(1), account(2), account(3));
    site.block(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);
    site.block(quill, fern)
        .await
        .assert_status(StatusCode::CREATED);

    // Newest block first.
    let blocks = site.walk_blocks(quill, 50).await;
    assert_eq!(blocks, [id(fern), id(moss)]);

    // Page edge: limit of 1.
    let blocks = site.walk_blocks(quill, 1).await;
    assert_eq!(blocks, [id(fern), id(moss)]);
}

#[sqlx::test(migrations = false)]
async fn lifting_a_block_restores_no_follow(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss) = (account(1), account(2));
    site.follow(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);
    site.follow(moss, quill)
        .await
        .assert_status(StatusCode::CREATED);

    // The block read: false before the block.
    assert_eq!(site.is_blocked(quill, moss).await.body["blocked"], false);

    site.block(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);

    // true after the block.
    let reply = site.is_blocked(quill, moss).await;
    assert_eq!(reply.body["blocked"], true);
    assert_eq!(reply.body["account"], id(moss));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    // The blocked account does not learn about the block.
    assert_eq!(site.is_blocked(moss, quill).await.body["blocked"], false);

    let reply = site.unblock(quill, moss).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(reply.header("cache-control"), Some("no-store"));

    // false after the lift.
    assert_eq!(site.is_blocked(quill, moss).await.body["blocked"], false);

    // No follow exists after the unblock.
    assert_eq!(site.counts(quill).await, (0, 0));
    assert_eq!(site.counts(moss).await, (0, 0));
    assert!(site.walk_blocks(quill, 50).await.is_empty());

    // But now moss can follow quill again.
    site.follow(moss, quill)
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(site.counts(quill).await, (0, 1));
}

#[sqlx::test(migrations = false)]
async fn blocking_and_lifting_twice_converge(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss) = (account(1), account(2));
    for status in [StatusCode::CREATED, StatusCode::OK] {
        site.block(quill, moss).await.assert_status(status);
        assert_eq!(site.walk_blocks(quill, 50).await, [id(moss)]);
        assert_eq!(site.events("social.blocked").await, 1);
        site.assert_counts_match_rows().await;
    }
    for _ in 0..2 {
        site.unblock(quill, moss)
            .await
            .assert_status(StatusCode::NO_CONTENT);
        assert!(site.walk_blocks(quill, 50).await.is_empty());
        assert_eq!(site.events("social.unblocked").await, 1);
        site.assert_counts_match_rows().await;
    }
}

#[sqlx::test(migrations = false)]
async fn block_limit_reached(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let limit = i32::try_from(ws_social::BLOCK_LIMIT).unwrap();
    sqlx::query(
        "INSERT INTO social.accounts (account, block_count, blocks_issued)
         VALUES ($1, $2, $2) ON CONFLICT (account) DO UPDATE
         SET block_count = $2, blocks_issued = $2",
    )
    .bind(quill.as_bytes().to_vec())
    .bind(limit)
    .execute(&site.pool)
    .await
    .unwrap();
    let reply = site.block(quill, account(2)).await;
    reply.assert_refused(StatusCode::CONFLICT, "block_limit_reached");
}

#[sqlx::test(migrations = false)]
async fn cannot_block_self(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let reply = site.block(quill, quill).await;
    reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_block_self");
}

#[sqlx::test(migrations = false)]
async fn a_deleted_account_cannot_be_blocked(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss) = (account(1), account(2));
    TestStanding::add(&site.pool, moss).await;
    TestStanding::delete(&site.pool, moss).await;
    let reply = site.block(quill, moss).await;
    reply.assert_refused(StatusCode::GONE, "account_deleted");
}

#[sqlx::test(migrations = false)]
async fn a_deletion_erases_the_blocks_of_and_naming_the_account(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss, fern) = (account(1), account(2), account(3));
    TestStanding::add(&site.pool, quill).await;
    for (blocker, blocked) in [(quill, moss), (moss, quill), (moss, fern)] {
        site.block(blocker, blocked)
            .await
            .assert_status(StatusCode::CREATED);
    }

    TestStanding::delete(&site.pool, quill).await;
    // Before the handler ran, the deleted account reads nothing and no
    // read shows it.
    assert_eq!(site.is_blocked(quill, moss).await.status, StatusCode::GONE);
    assert_eq!(site.is_blocked(moss, quill).await.body["blocked"], false);
    assert_eq!(site.walk_blocks(moss, 1).await, [id(fern)]);
    site.run_outbox().await;

    assert_eq!(site.block_rows_naming(quill).await, 0);
    assert_eq!(site.rows_naming(quill).await, (0, 0));
    assert_eq!(site.walk_blocks(moss, 1).await, [id(fern)]);
    site.assert_counts_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn the_export_holds_the_blocks_the_account_made(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss, fern) = (account(1), account(2), account(3));
    site.block(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);
    site.block(quill, fern)
        .await
        .assert_status(StatusCode::CREATED);
    // Moss blocks quill: quill's export does not hold that.
    site.block(moss, quill)
        .await
        .assert_status(StatusCode::CREATED);

    let records = site.export(quill).await;
    let block_records: Vec<_> = records.iter().filter(|r| r["kind"] == "block").collect();
    assert_eq!(block_records.len(), 2);
    assert_eq!(block_records[0]["data"]["account"], id(fern));
    assert_eq!(block_records[1]["data"]["account"], id(moss));
}

#[sqlx::test(migrations = false)]
async fn the_block_events_are_published(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss) = (account(1), account(2));
    site.follow(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);
    site.follow(moss, quill)
        .await
        .assert_status(StatusCode::CREATED);

    site.block(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);

    let events = site.all_events().await;
    let topics: Vec<&str> = events.iter().map(|(t, _)| t.as_str()).collect();
    // Two follows, then the block which also publishes unfollow + follower_removed.
    assert_eq!(
        topics,
        [
            "social.followed",
            "social.followed",
            "social.unfollowed",
            "social.follower_removed",
            "social.blocked",
        ]
    );

    site.unblock(quill, moss)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.events("social.unblocked").await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_block_removes_the_likes_between_the_two_and_refuses_new_ones(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss) = (account(1), account(2));
    let (quills, mosses) = (post(1), post(2));
    TestPosts::publish(&site.pool, quills, quill).await;
    TestPosts::publish(&site.pool, mosses, moss).await;
    for (liker, liked) in [(moss, quills), (quill, mosses), (quill, quills)] {
        site.like(liker, liked).await.assert_status(StatusCode::OK);
    }
    site.block(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);

    // The author's own like stays.
    assert_eq!(
        site.walk_likers(quill, quills, 50).await,
        (1, vec![id(quill)])
    );
    assert_eq!(site.walk_likers(moss, mosses, 50).await, (0, vec![]));
    for (liker, liked) in [(moss, quills), (quill, mosses)] {
        site.like(liker, liked)
            .await
            .assert_refused(StatusCode::CONFLICT, "like_not_allowed");
    }

    site.unblock(quill, moss)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.liked(moss, &[quills]).await, [false]);
    site.like(moss, quills).await.assert_status(StatusCode::OK);
}
