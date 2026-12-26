//! Events: each change writes exactly one, with the documented payload,
//! and a request that changes nothing, or is refused, writes none. The
//! tests that a failed change writes none, and that the event commits
//! with the change, need the test hooks and live in `src/tests`.

use crate::common;

use axum::body::Body;
use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;

/// Asserts that the outbox holds exactly `expected` after `before` events.
#[track_caller]
fn assert_new_events(all: &[(String, Value)], before: usize, expected: &[(&str, Value)]) {
    let new: Vec<(&str, &Value)> = all[before..]
        .iter()
        .map(|(topic, payload)| (topic.as_str(), payload))
        .collect();
    let expected: Vec<(&str, &Value)> = expected
        .iter()
        .map(|(topic, payload)| (*topic, payload))
        .collect();
    assert_eq!(new, expected);
}

#[sqlx::test(migrations = false)]
async fn each_follow_change_writes_exactly_one_event(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss) = (account(1), account(2));
    let pair = json!({"follower": id(quill), "followee": id(moss)});

    site.follow(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);
    assert_new_events(
        &site.all_events().await,
        0,
        &[("social.followed", pair.clone())],
    );

    site.unfollow(quill, moss)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_new_events(
        &site.all_events().await,
        1,
        &[("social.unfollowed", pair.clone())],
    );

    site.follow(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);
    site.remove(moss, quill)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_new_events(
        &site.all_events().await,
        2,
        &[
            ("social.followed", pair.clone()),
            ("social.follower_removed", pair),
        ],
    );
}

#[sqlx::test(migrations = false)]
async fn a_request_that_changes_nothing_writes_no_event(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss, wren) = (account(1), account(2), account(3));
    site.follow(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);
    let before = site.all_events().await.len();

    // Follow again, unfollow an account not followed, remove a follower
    // that does not follow, and every read.
    site.follow(quill, moss).await.assert_status(StatusCode::OK);
    site.unfollow(quill, wren)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.unfollow(moss, quill)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.remove(quill, moss)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.remove(moss, wren)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.unfollow(quill, quill)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.is_following(quill, moss)
        .await
        .assert_status(StatusCode::OK);
    site.following(quill, "")
        .await
        .assert_status(StatusCode::OK);
    site.followers(moss, "").await.assert_status(StatusCode::OK);
    site.me(quill).await.assert_status(StatusCode::OK);

    assert_eq!(site.all_events().await.len(), before);
}

#[sqlx::test(migrations = false)]
async fn refused_follow_requests_write_no_event(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss) = (account(1), account(2));
    site.fill_following(quill, ws_social::FOLLOWING_LIMIT).await;

    site.follow(quill, moss)
        .await
        .assert_refused(StatusCode::CONFLICT, "following_limit_reached");
    site.follow(moss, moss)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_follow_self");
    site.call("PUT", "/social/following/nope", Some(moss))
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.call(
        "PUT",
        &format!("/social/following/{}?x=1", id(quill)),
        Some(moss),
    )
    .await
    .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.call("PUT", &format!("/social/following/{}", id(quill)), None)
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "missing_signature");
    let reply = site
        .send(request(
            "PUT",
            &format!("/social/following/{}", id(quill)),
            Some(moss),
            Body::from("x"),
        ))
        .await;
    assert_eq!(reply.status, StatusCode::PAYLOAD_TOO_LARGE);
    // Removing a follower and unfollowing with a malformed id.
    site.call("DELETE", "/social/followers/nope", Some(moss))
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.call("DELETE", "/social/following/nope", Some(moss))
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");

    assert_eq!(site.all_events().await, Vec::new());
    assert_eq!(site.counts(moss).await, (0, 0));
}

#[sqlx::test(migrations = false)]
async fn follow_events_reach_a_subscriber(pool: PgPool) {
    // A subscription recorded before the change gets one delivery per
    // event, which shows the event went through ws-core's publish.
    let site = Site::start(pool).await;
    sqlx::query(
        "INSERT INTO ws_core.subscriptions (topic, handler)
         VALUES ('social.followed', 'probe.on_follow')",
    )
    .execute(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    site.follow(account(1), account(2))
        .await
        .assert_status(StatusCode::CREATED);
    let deliveries: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ws_core.deliveries d JOIN ws_core.events e ON e.id = d.event_id
         WHERE e.topic = 'social.followed' AND d.handler = 'probe.on_follow'",
    )
    .fetch_one(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(deliveries, 1);
}
