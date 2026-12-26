//! Follows of organisations and projects: whose page is public, what stays
//! when it stops being so, and who reads how many follow it.

use crate::common;

use axum::http::StatusCode;
use common::*;
use serde_json::json;
use sqlx::PgPool;
use ws_protocol::AccountId;

/// What `GET /social/following`, `GET /social/following/{id}` of both pages
/// and `GET /social/me` answer `caller`.
async fn followed(site: &Site, caller: AccountId) -> serde_json::Value {
    let list = site.following(caller, "").await.body["accounts"].clone();
    let mut each = Vec::new();
    for page in [ORGANISATION, PROJECT] {
        each.push(site.is_following(caller, page).await.body["following"].clone());
    }
    json!([list, each, site.me(caller).await.body["following_count"]])
}

/// Asserts that `caller` is told of neither page more than of [`NOTHING`].
async fn learns_nothing(site: &Site, caller: AccountId) {
    for (method, route) in [("PUT", "following"), ("GET", "pages")] {
        let ask = |page| {
            let path = format!("/social/{route}/{}", id(page));
            async move { site.call(method, &path, Some(caller)).await }
        };
        let nothing = ask(NOTHING).await;
        nothing.assert_refused(StatusCode::NOT_FOUND, "page_not_found");
        for page in [ORGANISATION, PROJECT] {
            let reply = ask(page).await;
            assert_eq!(
                (reply.status, reply.body),
                (nothing.status, nothing.body.clone())
            );
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_page_is_followed_while_it_is_public_and_its_follows_wait_for_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss) = (account(1), account(2));
    site.follow(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);
    let without = json!([[{"account": id(moss), "kind": "person"}], [false, false], 1]);

    learns_nothing(&site, quill).await;
    assert_eq!(followed(&site, quill).await, without);

    TestPages::publish(&site.pool, true).await;
    for page in [ORGANISATION, PROJECT] {
        site.follow(quill, page)
            .await
            .assert_status(StatusCode::CREATED);
        site.follow(quill, page).await.assert_status(StatusCode::OK);
    }
    let with = json!([
        [
            {"account": id(PROJECT), "kind": "project"},
            {"account": id(ORGANISATION), "kind": "organisation"},
            {"account": id(moss), "kind": "person"},
        ],
        [true, true],
        3,
    ]);
    assert_eq!(followed(&site, quill).await, with);

    // Its follower learns no more of a page that is not public any more than
    // a stranger, and can still end the follow.
    TestPages::publish(&site.pool, false).await;
    assert_eq!(followed(&site, quill).await, without);
    learns_nothing(&site, quill).await;
    // The export holds it, and says what it is.
    let hidden = json!({"kind": "following", "data": {"account": id(PROJECT), "kind": "project"}});
    assert_eq!(site.export(quill).await[0], hidden);
    TestPages::publish(&site.pool, true).await;
    assert_eq!(followed(&site, quill).await, with);
    TestPages::publish(&site.pool, false).await;
    for page in [ORGANISATION, PROJECT] {
        let ended = site.unfollow(quill, page).await;
        ended.assert_status(StatusCode::NO_CONTENT);
    }
    TestPages::publish(&site.pool, true).await;
    assert_eq!(followed(&site, quill).await, without);
}

/// Before the kind was recorded one could follow any id.
#[sqlx::test(migrations = false)]
async fn a_follow_without_a_kind_is_of_the_page_that_has_its_id(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    TestPages::publish(&site.pool, true).await;
    for page in [ORGANISATION, account(2)] {
        site.follow(quill, page)
            .await
            .assert_status(StatusCode::CREATED);
    }
    sqlx::query("UPDATE social.follows SET kind = NULL")
        .execute(&site.pool)
        .await
        .unwrap();
    let person = json!({"account": id(account(2)), "kind": "person"});
    let organisation = json!({"account": id(ORGANISATION), "kind": "organisation"});
    assert_eq!(
        followed(&site, quill).await,
        json!([[person, organisation], [true, false], 2])
    );
    TestPages::publish(&site.pool, false).await;
    assert_eq!(
        followed(&site, quill).await,
        json!([[person], [false, false], 1])
    );
}

#[sqlx::test(migrations = false)]
async fn only_members_read_how_many_follow_a_page(pool: PgPool) {
    let site = Site::start(pool).await;
    let (member, former, follower) = (account(1), account(2), account(3));
    TestPages::publish(&site.pool, true).await;
    for page in [ORGANISATION, PROJECT] {
        site.follow(follower, page)
            .await
            .assert_status(StatusCode::CREATED);
    }
    TestPages::publish(&site.pool, false).await;
    for (members, readers) in [
        (
            "UPDATE test_pages.pages SET members =
                 ARRAY[decode(repeat('01', 16), 'hex'), decode(repeat('02', 16), 'hex')]",
            &[member, former][..],
        ),
        (
            "UPDATE test_pages.pages SET members = ARRAY[decode(repeat('01', 16), 'hex')]",
            &[member],
        ),
    ] {
        TestPages::run(&site.pool, members).await;
        for (reader, page) in readers
            .iter()
            .flat_map(|r| [(r, ORGANISATION), (r, PROJECT)])
        {
            let count = json!({"page": id(page), "follower_count": 1});
            assert_eq!(site.page(*reader, page).await.body, count);
        }
    }
    learns_nothing(&site, former).await;
    learns_nothing(&site, follower).await;
    let person = site.page(follower, member).await;
    person.assert_refused(StatusCode::NOT_FOUND, "page_not_found");
}
