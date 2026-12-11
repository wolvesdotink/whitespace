//! The routes one by one: statuses, bodies, refusals, idempotence, the
//! follow limit and the page walks.

mod common;

use axum::body::Body;
use axum::http::StatusCode;
use common::*;
use serde_json::json;
use sqlx::PgPool;
use ws_social::{DEFAULT_PAGE_LIMIT, FOLLOWING_LIMIT, MAX_PAGE_LIMIT};

/// Asserts the answer may not be stored.
#[track_caller]
fn assert_no_store(reply: &Reply) {
    assert_eq!(reply.header("cache-control"), Some("no-store"), "{reply:?}");
    assert_eq!(reply.headers.get_all("cache-control").iter().count(), 1);
}

#[sqlx::test(migrations = false)]
async fn a_follow_begins_once_and_reads_back(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss, wren) = (account(1), account(2), account(3));

    let reply = site.follow(quill, moss).await;
    assert_eq!(
        reply.assert_status(StatusCode::CREATED),
        &json!({"account": id(moss), "following": true})
    );
    assert_eq!(
        reply.header("location"),
        Some(format!("/social/following/{}", id(moss)).as_str())
    );
    assert_no_store(&reply);

    // Again: nothing changes, and the answer says so.
    let reply = site.follow(quill, moss).await;
    assert_eq!(
        reply.assert_status(StatusCode::OK),
        &json!({"account": id(moss), "following": true})
    );
    assert_eq!(reply.header("location"), None);
    assert_no_store(&reply);

    let reply = site.is_following(quill, moss).await;
    assert_eq!(
        reply.assert_status(StatusCode::OK),
        &json!({"account": id(moss), "following": true})
    );
    assert_no_store(&reply);
    // The other direction, and an account nobody follows.
    assert_eq!(
        site.is_following(moss, quill).await.body,
        json!({"account": id(quill), "following": false})
    );
    assert_eq!(
        site.is_following(quill, wren).await.body,
        json!({"account": id(wren), "following": false})
    );
    assert_eq!(site.counts(quill).await, (1, 0));
    assert_eq!(site.counts(moss).await, (0, 1));
}

#[sqlx::test(migrations = false)]
async fn an_unfollow_is_idempotent(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss) = (account(1), account(2));
    site.follow(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);
    for _ in 0..2 {
        let reply = site.unfollow(quill, moss).await;
        reply.assert_status(StatusCode::NO_CONTENT);
        assert_eq!(reply.body, serde_json::Value::Null);
        assert_no_store(&reply);
    }
    assert_eq!(
        site.is_following(quill, moss).await.body["following"],
        false
    );
    assert_eq!(site.counts(quill).await, (0, 0));
    assert_eq!(site.counts(moss).await, (0, 0));
    // An account that never followed anyone, towards one never followed.
    site.unfollow(account(7), account(8))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.assert_counts_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn removing_a_follower_is_idempotent_and_does_not_block(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss) = (account(1), account(2));
    site.follow(moss, quill)
        .await
        .assert_status(StatusCode::CREATED);
    // Quill also follows moss: removing moss as a follower leaves it.
    site.follow(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);

    for _ in 0..2 {
        let reply = site.remove(quill, moss).await;
        reply.assert_status(StatusCode::NO_CONTENT);
        assert_no_store(&reply);
    }
    assert_eq!(site.walk(quill, true, 10).await, Vec::<String>::new());
    assert_eq!(site.walk(quill, false, 10).await, [id(moss)]);
    assert_eq!(
        site.is_following(moss, quill).await.body["following"],
        false
    );
    assert_eq!(site.counts(quill).await, (1, 0));
    assert_eq!(site.counts(moss).await, (0, 1));

    // Moss may follow again.
    site.follow(moss, quill)
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(site.walk(quill, true, 10).await, [id(moss)]);
    // A follower that never followed.
    site.remove(quill, account(9))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.assert_counts_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn an_account_cannot_follow_itself(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let reply = site.follow(quill, quill).await;
    reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_follow_self");
    assert_no_store(&reply);
    // The other routes answer for oneself as for anyone the caller does
    // not follow.
    assert_eq!(
        site.is_following(quill, quill).await.body,
        json!({"account": id(quill), "following": false})
    );
    site.unfollow(quill, quill)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.remove(quill, quill)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.counts(quill).await, (0, 0));
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM social.accounts")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(rows, 0, "a refused or empty change stored an account");
}

#[sqlx::test(migrations = false)]
async fn malformed_account_ids_are_refused_on_every_route_that_takes_one(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let good = id(account(0xab));
    for bad in [
        good.to_uppercase(),
        good[..31].to_owned(),
        format!("{good}0"),
        "z".repeat(32),
        "me".to_owned(),
        "%C3%A9".repeat(16),
    ] {
        for (method, prefix) in [
            ("PUT", "following"),
            ("DELETE", "following"),
            ("GET", "following"),
            ("DELETE", "followers"),
        ] {
            let reply = site
                .call(method, &format!("/social/{prefix}/{bad}"), Some(quill))
                .await;
            reply.assert_refused(StatusCode::BAD_REQUEST, "malformed");
            assert_no_store(&reply);
        }
    }
    assert_eq!(site.counts(quill).await, (0, 0));
}

#[sqlx::test(migrations = false)]
async fn a_query_the_route_does_not_take_is_refused(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let other = id(account(2));
    for (method, path) in [
        ("PUT", format!("/social/following/{other}?x=1")),
        ("DELETE", format!("/social/following/{other}?x=1")),
        ("GET", format!("/social/following/{other}?limit=1")),
        ("DELETE", format!("/social/followers/{other}?cursor=1")),
        ("GET", "/social/me?x".to_owned()),
        ("GET", "/social/following?limit=1&sort=random".to_owned()),
        ("GET", "/social/followers?limit=1&limit=2".to_owned()),
        ("GET", "/social/following?a=1&b=2&c=3".to_owned()),
    ] {
        let reply = site.call(method, &path, Some(quill)).await;
        reply.assert_refused(StatusCode::BAD_REQUEST, "malformed");
        assert_no_store(&reply);
    }
    // Nothing was followed.
    assert_eq!(site.counts(quill).await, (0, 0));
}

#[sqlx::test(migrations = false)]
async fn a_body_is_refused_before_anything_else(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let other = id(account(2));
    for (method, path) in [
        ("PUT", format!("/social/following/{other}")),
        ("DELETE", format!("/social/following/{other}")),
        ("GET", format!("/social/following/{other}")),
        ("GET", "/social/following".to_owned()),
        ("GET", "/social/followers".to_owned()),
        ("DELETE", format!("/social/followers/{other}")),
        ("GET", "/social/me".to_owned()),
    ] {
        let reply = site
            .send(request(method, &path, Some(quill), Body::from("{}")))
            .await;
        assert_eq!(
            reply.status,
            StatusCode::PAYLOAD_TOO_LARGE,
            "{method} {path}"
        );
        assert_no_store(&reply);
    }
    assert_eq!(site.counts(quill).await, (0, 0));
}

#[sqlx::test(migrations = false)]
async fn unsigned_requests_are_refused(pool: PgPool) {
    let site = Site::start(pool).await;
    let other = id(account(2));
    for (method, path) in [
        ("PUT", format!("/social/following/{other}")),
        ("GET", "/social/me".to_owned()),
        ("GET", "/social/following/not-an-id".to_owned()),
    ] {
        let reply = site.call(method, &path, None).await;
        reply.assert_refused(StatusCode::UNAUTHORIZED, "missing_signature");
        assert_no_store(&reply);
        let reply = site
            .send(
                axum::http::Request::builder()
                    .method(method)
                    .uri(&path)
                    .header("whitespace-signature", "test nope")
                    .body(Body::empty())
                    .unwrap_or_else(|err| panic!("{err}")),
            )
            .await;
        reply.assert_refused(StatusCode::UNAUTHORIZED, "bad_signature");
    }
}

#[sqlx::test(migrations = false)]
async fn other_methods_are_not_allowed(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    for (method, path) in [
        ("POST", format!("/social/following/{}", id(account(2)))),
        ("PUT", "/social/following".to_owned()),
        ("PUT", format!("/social/followers/{}", id(account(2)))),
        ("DELETE", "/social/me".to_owned()),
    ] {
        let reply = site.call(method, &path, Some(quill)).await;
        assert_eq!(
            reply.status,
            StatusCode::METHOD_NOT_ALLOWED,
            "{method} {path}"
        );
        assert_no_store(&reply);
    }
}

#[sqlx::test(migrations = false)]
async fn the_follow_limit_holds_at_its_edge(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    site.fill_following(quill, FOLLOWING_LIMIT - 1).await;
    assert_eq!(
        site.me(quill).await.body,
        json!({
            "following_count": FOLLOWING_LIMIT - 1,
            "follower_count": 0,
            "following_limit": FOLLOWING_LIMIT,
        })
    );

    // The last follow within the limit.
    site.follow(quill, account(2))
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(site.counts(quill).await.0, u64::from(FOLLOWING_LIMIT));
    // One more is refused, and changes nothing.
    let reply = site.follow(quill, account(3)).await;
    reply.assert_refused(StatusCode::CONFLICT, "following_limit_reached");
    assert_no_store(&reply);
    assert_eq!(site.counts(quill).await.0, u64::from(FOLLOWING_LIMIT));
    assert_eq!(
        site.is_following(quill, account(3)).await.body["following"],
        false
    );
    assert_eq!(site.counts(account(3)).await, (0, 0));
    // A follow that exists already succeeds at the limit.
    site.follow(quill, account(2))
        .await
        .assert_status(StatusCode::OK);
    // Others can still follow an account at the limit.
    site.follow(account(3), quill)
        .await
        .assert_status(StatusCode::CREATED);
    // After an unfollow there is room for one again.
    site.unfollow(quill, account(2))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.follow(quill, account(3))
        .await
        .assert_status(StatusCode::CREATED);
    site.follow(quill, account(2))
        .await
        .assert_refused(StatusCode::CONFLICT, "following_limit_reached");
    site.assert_counts_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn lists_are_newest_first_with_a_default_and_a_largest_page(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let others: Vec<_> = (0..=MAX_PAGE_LIMIT).map(|i| many(i)).collect();
    for &other in &others {
        site.follow(quill, other)
            .await
            .assert_status(StatusCode::CREATED);
        site.follow(other, quill)
            .await
            .assert_status(StatusCode::CREATED);
    }
    let newest_first: Vec<String> = others.iter().rev().map(|&o| id(o)).collect();

    for followers in [false, true] {
        let first = |query: &'static str| {
            let site = site.clone();
            async move {
                if followers {
                    site.followers(quill, query).await
                } else {
                    site.following(quill, query).await
                }
            }
        };
        // No limit: 50.
        let reply = first("").await;
        assert_no_store(&reply);
        let page = reply.accounts();
        assert_eq!(page.len(), DEFAULT_PAGE_LIMIT as usize);
        assert_eq!(page, newest_first[..DEFAULT_PAGE_LIMIT as usize]);
        assert!(reply.next_cursor().is_some());
        // The largest page, and the list holds one more.
        let reply = first("limit=100").await;
        assert_eq!(reply.accounts(), newest_first[..100]);
        let cursor = reply.next_cursor().unwrap_or_else(|| panic!("no cursor"));
        let path = if followers {
            "/social/followers"
        } else {
            "/social/following"
        };
        let reply = site
            .call(
                "GET",
                &format!("{path}?cursor={cursor}&limit=100"),
                Some(quill),
            )
            .await;
        assert_eq!(reply.accounts(), newest_first[100..]);
        assert_eq!(reply.next_cursor(), None);
        assert_eq!(reply.body["next_cursor"], serde_json::Value::Null);
        // The smallest page.
        let reply = first("limit=1").await;
        assert_eq!(reply.accounts(), newest_first[..1]);
        // Over and under the bounds.
        for bad in [
            "limit=0",
            "limit=101",
            "limit=",
            "limit=x",
            "limit=-1",
            "limit=1000",
        ] {
            let reply = first(bad).await;
            reply.assert_refused(StatusCode::BAD_REQUEST, "invalid_limit");
            assert_no_store(&reply);
        }
        // A walk with any page size shows the whole list once.
        assert_eq!(site.walk(quill, followers, 7).await, newest_first);
    }
    // An account with no follows has empty lists.
    let reply = site.following(account(9), "").await;
    assert_eq!(
        reply.assert_status(StatusCode::OK),
        &json!({"accounts": [], "next_cursor": null})
    );
    let reply = site.me(account(9)).await;
    assert_eq!(
        reply.assert_status(StatusCode::OK),
        &json!({"following_count": 0, "follower_count": 0, "following_limit": FOLLOWING_LIMIT})
    );
    assert_no_store(&reply);
}

#[sqlx::test(migrations = false)]
async fn a_list_refuses_cursors_it_did_not_give_out(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    for i in 0..3 {
        site.follow(quill, many(i))
            .await
            .assert_status(StatusCode::CREATED);
        site.follow(many(i), quill)
            .await
            .assert_status(StatusCode::CREATED);
    }
    let following = site
        .following(quill, "limit=1")
        .await
        .next_cursor()
        .unwrap_or_else(|| panic!("no cursor"));
    let followers = site
        .followers(quill, "limit=1")
        .await
        .next_cursor()
        .unwrap_or_else(|| panic!("no cursor"));
    assert_ne!(following, followers);
    for (path, cursor) in [
        ("/social/following", followers.clone()),
        ("/social/followers", following.clone()),
        ("/social/following", String::new()),
        ("/social/following", following[..17].to_owned()),
        ("/social/following", format!("{following}0")),
        ("/social/following", "01000000000000000A".to_owned()),
        ("/social/following", "x".repeat(18)),
        ("/social/following", "010000000000000000".to_owned()),
        ("/social/following", "01ffffffffffffffff".to_owned()),
        ("/social/following", "x".repeat(512)),
    ] {
        let reply = site
            .call("GET", &format!("{path}?cursor={cursor}"), Some(quill))
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{path} {cursor}");
        reply.assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor");
        assert_no_store(&reply);
    }
}

#[sqlx::test(migrations = false)]
async fn a_walk_is_stable_while_the_list_changes(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    // Quill follows ten accounts, so the list is many(9) down to many(0).
    for i in 0..10 {
        site.follow(quill, many(i))
            .await
            .assert_status(StatusCode::CREATED);
    }

    let page = site.following(quill, "limit=3").await;
    let mut seen = page.accounts();
    assert_eq!(seen, [id(many(9)), id(many(8)), id(many(7))]);
    let mut cursor = page.next_cursor();

    // During the walk: a new follow, an unfollow of an account not yet
    // shown, an unfollow of one already shown, and a follow again of one
    // already shown, which makes it the newest.
    site.follow(quill, many(10))
        .await
        .assert_status(StatusCode::CREATED);
    site.unfollow(quill, many(4))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.unfollow(quill, many(8))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.unfollow(quill, many(9))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.follow(quill, many(9))
        .await
        .assert_status(StatusCode::CREATED);
    // And one change in the middle of the walk.
    let mut changed = false;
    while let Some(next) = cursor {
        let page = site
            .following(quill, &format!("limit=3&cursor={next}"))
            .await;
        seen.extend(page.accounts());
        cursor = page.next_cursor();
        if !changed {
            changed = true;
            site.unfollow(quill, many(1))
                .await
                .assert_status(StatusCode::NO_CONTENT);
        }
    }

    // Each account at most once, and every follow from before the walk
    // that was not removed before the walk reached it.
    let mut unique = seen.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), seen.len(), "{seen:?}");
    let expected: Vec<String> = [9, 8, 7, 6, 5, 3, 2, 0].map(|i| id(many(i))).into();
    assert_eq!(seen, expected);
    // A new walk shows the list as it is now, newest first.
    let now: Vec<String> = [9, 10, 7, 6, 5, 3, 2, 0].map(|i| id(many(i))).into();
    assert_eq!(site.walk(quill, false, 3).await, now);
}

#[sqlx::test(migrations = false)]
async fn a_followers_walk_is_stable_while_followers_come_and_go(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    for i in 0..6 {
        site.follow(many(i), quill)
            .await
            .assert_status(StatusCode::CREATED);
    }
    let page = site.followers(quill, "limit=2").await;
    let mut seen = page.accounts();
    assert_eq!(seen, [id(many(5)), id(many(4))]);
    let mut cursor = page.next_cursor();
    // A new follower, a removed follower not yet shown, and a follower
    // that unfollows and follows again.
    site.follow(many(6), quill)
        .await
        .assert_status(StatusCode::CREATED);
    site.remove(quill, many(2))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.unfollow(many(5), quill)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.follow(many(5), quill)
        .await
        .assert_status(StatusCode::CREATED);
    while let Some(next) = cursor {
        let page = site
            .followers(quill, &format!("limit=2&cursor={next}"))
            .await;
        seen.extend(page.accounts());
        cursor = page.next_cursor();
    }
    let expected: Vec<String> = [5, 4, 3, 1, 0].map(|i| id(many(i))).into();
    assert_eq!(seen, expected);
    assert_eq!(site.counts(quill).await, (0, 6));
}
