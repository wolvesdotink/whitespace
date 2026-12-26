//! The likes of posts: liking and taking a like back, the caller's own
//! likes for a page of posts, the author's total and list, and what a
//! deletion of a post or an account leaves. Of the likes of stories, what
//! differs: which routes know them, the caller's list and the end of a story.
//!
//! The posts and stories here come from the stand-ins `TestPosts` and
//! `TestStories` in `tests/common`; `bins/ws-api/tests/likes.rs` and
//! `bins/ws-api/tests/stories.rs` run the same routes against the real modules.

use crate::common;

use axum::http::StatusCode;
use common::*;
use serde_json::json;
use sqlx::PgPool;
use ws_protocol::{AccountId, ContentId};

const QUILL: u8 = 1;
const MOSS: u8 = 2;
const WREN: u8 = 3;
const FERN: u8 = 4;

/// A site where quill published the post `post(1)`.
async fn with_post(pool: PgPool) -> (Site, ContentId) {
    let site = Site::start(pool).await;
    let quills = post(1);
    TestPosts::publish(&site.pool, quills, account(QUILL)).await;
    (site, quills)
}

#[sqlx::test(migrations = false)]
async fn liking_twice_and_taking_back_twice_each_end_in_one_state(pool: PgPool) {
    let (site, quills) = with_post(pool).await;
    let (quill, moss) = (account(QUILL), account(MOSS));

    let first = site.like(moss, quills).await;
    assert_eq!(
        first.assert_status(StatusCode::OK),
        &json!({"post_id": quills.to_text(), "liked": true})
    );
    assert_eq!(first.header("cache-control"), Some("no-store"));
    // A retry, as after a lost answer, gets the same answer.
    let again = site.like(moss, quills).await;
    assert_eq!(again.status, first.status);
    assert_eq!(again.body, first.body);
    assert_eq!(site.liked(moss, &[quills]).await, [true]);
    assert_eq!(
        site.walk_likers(quill, quills, 50).await,
        (1, vec![id(moss)])
    );

    for _ in 0..2 {
        let reply = site.unlike(moss, quills).await;
        reply.assert_status(StatusCode::NO_CONTENT);
        assert_eq!(reply.body, serde_json::Value::Null);
        assert_eq!(reply.header("cache-control"), Some("no-store"));
    }
    assert_eq!(site.liked(moss, &[quills]).await, [false]);
    assert_eq!(site.walk_likers(quill, quills, 50).await, (0, vec![]));
    // A like publishes nothing: no event carries the liker and the post.
    assert!(site.all_events().await.is_empty());
    site.assert_like_totals_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn an_author_may_like_their_own_post(pool: PgPool) {
    let (site, quills) = with_post(pool).await;
    let quill = account(QUILL);
    site.like(quill, quills).await.assert_status(StatusCode::OK);
    assert_eq!(site.liked(quill, &[quills]).await, [true]);
    assert_eq!(
        site.walk_likers(quill, quills, 50).await,
        (1, vec![id(quill)])
    );
}

#[sqlx::test(migrations = false)]
async fn a_post_that_is_not_published_cannot_be_liked(pool: PgPool) {
    let (site, quills) = with_post(pool).await;
    let (quill, moss, wren) = (account(QUILL), account(MOSS), account(WREN));

    // Never published.
    site.like(moss, post(99))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    // Deleted by its account.
    let deleted = post(2);
    TestPosts::publish(&site.pool, deleted, quill).await;
    TestPosts::delete(&site.pool, deleted).await;
    site.like(moss, deleted)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    // Of an account the hub deleted, before the posts module removed it.
    let wrens = post(3);
    TestPosts::publish(&site.pool, wrens, wren).await;
    TestStanding::add(&site.pool, wren).await;
    TestStanding::delete(&site.pool, wren).await;
    site.like(moss, wrens)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    // Taking back a like that never was, of any of them, changes nothing.
    for gone in [post(99), deleted, wrens] {
        site.unlike(moss, gone)
            .await
            .assert_status(StatusCode::NO_CONTENT);
    }
    for gone in [post(99), deleted, wrens] {
        assert_eq!(site.like_rows(gone).await, (0, 0));
    }
    // A deleted liker gets 410 for every route.
    TestStanding::add(&site.pool, moss).await;
    TestStanding::delete(&site.pool, moss).await;
    site.like(moss, quills)
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
    site.unlike(moss, quills)
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
    site.likes(moss, &[quills])
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
    // A deleted author too.
    TestStanding::add(&site.pool, quill).await;
    TestStanding::delete(&site.pool, quill).await;
    site.likers(quill, quills, "")
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
}

#[sqlx::test(migrations = false)]
async fn one_request_tells_the_caller_its_likes_of_a_page_of_posts(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss, wren) = (account(QUILL), account(MOSS), account(WREN));
    let posts: Vec<ContentId> = (1..=50).map(post).collect();
    for (n, post) in posts.iter().enumerate() {
        let author = if n % 2 == 0 { quill } else { wren };
        TestPosts::publish(&site.pool, *post, author).await;
    }
    for post in posts.iter().step_by(3) {
        site.like(moss, *post).await.assert_status(StatusCode::OK);
    }
    // Wren's likes are not moss's.
    site.like(wren, posts[1])
        .await
        .assert_status(StatusCode::OK);
    let expected: Vec<bool> = (0..50).map(|n| n % 3 == 0).collect();
    assert_eq!(site.liked(moss, &posts).await, expected);
    // The order of the request, a repeated id, and a post nobody published.
    let asked = [posts[3], post(200), posts[0], posts[1], posts[3]];
    assert_eq!(
        site.liked(moss, &asked).await,
        [true, false, true, false, true]
    );

    // A post deleted by its account is not liked any more, at once, before
    // the handler removes the like.
    TestPosts::delete(&site.pool, posts[0]).await;
    assert_eq!(site.like_rows(posts[0]).await, (1, 1));
    assert_eq!(
        site.liked(moss, &posts[..4]).await,
        [false, false, false, true]
    );
    // Nor are the posts of a deleted account.
    TestStanding::add(&site.pool, wren).await;
    TestStanding::delete(&site.pool, wren).await;
    assert_eq!(site.liked(moss, &posts[3..4]).await, [false]);
    assert_eq!(site.liked(moss, &posts[6..7]).await, [true]);

    // Refused: no ids, more than 50, a bad id, another parameter.
    let ids = |posts: &[ContentId]| {
        posts
            .iter()
            .map(ContentId::to_text)
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut many = posts.clone();
    many.push(post(51));
    for query in [
        String::new(),
        "post_ids=".to_owned(),
        format!("post_ids={}", ids(&many)),
        format!("post_ids={},nope", ids(&posts[..1])),
        format!(
            "post_ids={}&post_ids={}",
            ids(&posts[..1]),
            ids(&posts[1..2])
        ),
        format!("post_ids={}&limit=1", ids(&posts[..1])),
    ] {
        site.call("GET", &format!("/social/post-likes?{query}"), Some(moss))
            .await
            .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    }
}

#[sqlx::test(migrations = false)]
async fn the_author_walks_the_likes_newest_first(pool: PgPool) {
    let (site, quills) = with_post(pool).await;
    let quill = account(QUILL);
    let likers: Vec<AccountId> = (10..17).map(account).collect();
    for liker in &likers {
        site.like(*liker, quills)
            .await
            .assert_status(StatusCode::OK);
    }
    let newest_first: Vec<String> = likers.iter().rev().map(|a| id(*a)).collect();
    for limit in [1, 2, 3, 7, 100] {
        assert_eq!(
            site.walk_likers(quill, quills, limit).await,
            (7, newest_first.clone()),
            "limit {limit}"
        );
    }
    // A like taken back and given again counts as new.
    site.unlike(likers[0], quills)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.like(likers[0], quills)
        .await
        .assert_status(StatusCode::OK);
    let (total, order) = site.walk_likers(quill, quills, 3).await;
    assert_eq!(total, 7);
    assert_eq!(order[0], id(likers[0]));
    assert_eq!(order[1..], newest_first[..6]);

    // A walk shows each like once while likes come and go: a like that
    // began after the first page is not in it, one taken back before the
    // walk reaches it is not either.
    let first = site.likers(quill, quills, "limit=2").await;
    let mut seen = first.accounts();
    let mut cursor = first.next_cursor();
    site.like(account(40), quills)
        .await
        .assert_status(StatusCode::OK);
    site.unlike(likers[3], quills)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    while let Some(next) = cursor {
        let page = site
            .likers(quill, quills, &format!("limit=2&cursor={next}"))
            .await;
        seen.extend(page.accounts());
        cursor = page.next_cursor();
    }
    let mut expected = order.clone();
    expected.retain(|a| *a != id(likers[3]));
    assert_eq!(seen, expected);

    // Refusals of the query, the same for every caller.
    let following = site.following(quill, "limit=1").await;
    assert!(following.next_cursor().is_none());
    site.follow(quill, account(50)).await;
    site.follow(quill, account(51)).await;
    let cursor = site
        .following(quill, "limit=1")
        .await
        .next_cursor()
        .unwrap_or_else(|| panic!("no cursor"));
    for caller in [quill, account(MOSS)] {
        site.likers(caller, quills, &format!("cursor={cursor}"))
            .await
            .assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor");
        site.likers(caller, quills, "limit=0")
            .await
            .assert_refused(StatusCode::BAD_REQUEST, "invalid_limit");
        site.likers(caller, quills, "sort=newest")
            .await
            .assert_refused(StatusCode::BAD_REQUEST, "malformed");
        site.call("GET", "/social/post-likes/nope/likers", Some(caller))
            .await
            .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    }
    site.assert_like_totals_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn nobody_but_the_author_reads_the_likes_of_a_post(pool: PgPool) {
    let (site, quills) = with_post(pool).await;
    let (quill, moss, wren) = (account(QUILL), account(MOSS), account(WREN));
    site.like(moss, quills).await.assert_status(StatusCode::OK);
    site.like(wren, quills).await.assert_status(StatusCode::OK);
    // A post nobody published, and one that nobody liked.
    let unliked = post(2);
    TestPosts::publish(&site.pool, unliked, quill).await;
    let nothing = site.likers(moss, post(99), "").await;
    nothing.assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    // A liker who is not the author, and a stranger, get exactly the answer
    // for a post that does not exist: no total, no liker, no other status.
    for caller in [moss, account(FERN)] {
        for post in [quills, unliked] {
            for query in ["", "limit=1", "limit=100"] {
                let reply = site.likers(caller, post, query).await;
                assert_eq!(reply, nothing, "{query}");
            }
        }
    }
    let author = site.likers(quill, quills, "").await;
    assert_eq!(
        author.assert_status(StatusCode::OK),
        &json!({
            "post_id": quills.to_text(),
            "total": 2,
            "accounts": [{"account": id(wren)}, {"account": id(moss)}],
            "next_cursor": null,
        })
    );
    assert_eq!(author.header("cache-control"), Some("no-store"));
    assert_eq!(
        site.walk_likers(quill, unliked, 50).await,
        (0, Vec::<String>::new())
    );
    // A deleted post's likes are gone for its author too, at once.
    TestPosts::delete(&site.pool, quills).await;
    site.likers(quill, quills, "")
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    // Without a signature, every route gets 401.
    for (method, path) in [
        ("PUT", format!("/social/post-likes/{}", unliked.to_text())),
        (
            "DELETE",
            format!("/social/post-likes/{}", unliked.to_text()),
        ),
        (
            "GET",
            format!("/social/post-likes?post_ids={}", unliked.to_text()),
        ),
        (
            "GET",
            format!("/social/post-likes/{}/likers", unliked.to_text()),
        ),
    ] {
        site.call(method, &path, None)
            .await
            .assert_refused(StatusCode::UNAUTHORIZED, "missing_signature");
    }
}

#[sqlx::test(migrations = false)]
async fn a_deleted_post_loses_its_likes_for_good(pool: PgPool) {
    let (site, quills) = with_post(pool).await;
    let quill = account(QUILL);
    // More likes than one batch of the handler removes.
    for n in 0..150u32 {
        site.like(many(n), quills)
            .await
            .assert_status(StatusCode::OK);
    }
    let kept = post(2);
    TestPosts::publish(&site.pool, kept, quill).await;
    site.like(many(0), kept).await.assert_status(StatusCode::OK);
    TestPosts::delete(&site.pool, quills).await;
    assert_eq!(site.like_rows(quills).await, (150, 1));
    site.run_outbox().await;
    assert_eq!(site.like_rows(quills).await, (0, 0));
    // A second delivery of the event changes nothing.
    let mut tx = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let event = ws_core::PostDeleted {
        post_id: quills.to_text(),
        account: id(quill),
    };
    ws_core::publish(&mut tx, &event)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    site.run_outbox().await;
    assert_eq!(site.like_rows(quills).await, (0, 0));
    // The post's id is never published again, so no like comes back.
    site.like(many(1), quills)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    assert_eq!(site.like_rows(quills).await, (0, 0));
    assert_eq!(
        site.walk_likers(quill, kept, 50).await,
        (1, vec![id(many(0))])
    );
    site.assert_like_totals_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn a_deleted_account_takes_its_likes_and_the_likes_of_its_posts(pool: PgPool) {
    let (site, quills) = with_post(pool).await;
    let (quill, moss, wren) = (account(QUILL), account(MOSS), account(WREN));
    let mosss = post(2);
    TestPosts::publish(&site.pool, mosss, moss).await;
    // Moss likes more posts than one batch of the handler removes.
    let liked: Vec<ContentId> = (100..250).map(post).collect();
    for post in &liked {
        TestPosts::publish(&site.pool, *post, wren).await;
        site.like(moss, *post).await.assert_status(StatusCode::OK);
        site.like(wren, *post).await.assert_status(StatusCode::OK);
    }
    site.like(moss, quills).await.assert_status(StatusCode::OK);
    site.like(wren, quills).await.assert_status(StatusCode::OK);
    site.like(quill, mosss).await.assert_status(StatusCode::OK);
    site.like(wren, mosss).await.assert_status(StatusCode::OK);
    TestStanding::add(&site.pool, moss).await;
    TestStanding::delete(&site.pool, moss).await;

    // At once: the author's list leaves moss out, and the total still
    // counts its like until the handler has run.
    assert_eq!(
        site.walk_likers(quill, quills, 1).await,
        (2, vec![id(wren)])
    );
    // Moss's post is gone for its likers.
    assert_eq!(site.liked(quill, &[mosss]).await, [false]);
    site.run_outbox().await;
    assert_eq!(
        site.walk_likers(quill, quills, 1).await,
        (1, vec![id(wren)])
    );
    assert_eq!(site.like_rows(mosss).await, (0, 0));
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM social.post_likes WHERE liker = $1)
              + (SELECT count(*) FROM social.liked_posts WHERE author = $1)",
    )
    .bind(moss.as_bytes().to_vec())
    .fetch_one(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(left, 0);
    for post in &liked {
        assert_eq!(site.walk_likers(wren, *post, 50).await, (1, vec![id(wren)]));
    }
    site.assert_like_totals_match_rows().await;
    // The handler is idempotent.
    let mut tx = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    ws_core::publish(&mut tx, &ws_core::AccountDeleted::new(&moss))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    site.run_outbox().await;
    site.assert_like_totals_match_rows().await;
    assert_eq!(
        site.walk_likers(quill, quills, 1).await,
        (1, vec![id(wren)])
    );
}

#[sqlx::test(migrations = false)]
async fn the_export_holds_the_likes_given_and_received(pool: PgPool) {
    let (site, quills) = with_post(pool).await;
    let (quill, moss, wren) = (account(QUILL), account(MOSS), account(WREN));
    // More than one page of each kind.
    let wrens: Vec<ContentId> = (100..205).map(post).collect();
    for post in &wrens {
        TestPosts::publish(&site.pool, *post, wren).await;
        site.like(quill, *post).await.assert_status(StatusCode::OK);
    }
    for n in 0..103u32 {
        site.like(many(n), quills)
            .await
            .assert_status(StatusCode::OK);
    }
    site.like(moss, quills).await.assert_status(StatusCode::OK);
    // A deleted liker is left out, as in the author's list.
    TestStanding::add(&site.pool, moss).await;
    TestStanding::delete(&site.pool, moss).await;

    let records = site.export(quill).await;
    let given: Vec<String> = records
        .iter()
        .filter(|record| record["kind"] == "post_like")
        .map(|record| {
            assert_eq!(record["data"].as_object().map(|o| o.len()), Some(1));
            record["data"]["post_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    let mut expected: Vec<String> = wrens.iter().map(ContentId::to_text).collect();
    expected.sort();
    assert_eq!(given, expected);
    let received: Vec<(String, String)> = records
        .iter()
        .filter(|record| record["kind"] == "like_received")
        .map(|record| {
            assert_eq!(record["data"].as_object().map(|o| o.len()), Some(2));
            (
                record["data"]["post_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                record["data"]["account"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
        .collect();
    let newest_first: Vec<(String, String)> = (0..103u32)
        .rev()
        .map(|n| (quills.to_text(), id(many(n))))
        .collect();
    assert_eq!(received, newest_first);
    // Wren's export holds quill's likes of its posts.
    let wren_records = site.export(wren).await;
    assert_eq!(
        wren_records
            .iter()
            .filter(|record| record["kind"] == "like_received"
                && record["data"]["account"] == id(quill))
            .count(),
        105
    );
}

/// Each operation of [`any_order_of_likes_ends_in_the_state_of_the_last`]:
/// an account of two likes or takes back its like.
#[derive(Debug, Clone, Copy)]
struct Step {
    liker: AccountId,
    like: bool,
}

#[sqlx::test(migrations = false)]
async fn any_order_of_likes_ends_in_the_state_of_the_last(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(QUILL);
    let likers = [account(MOSS), account(WREN)];
    let steps: Vec<Step> = likers
        .iter()
        .flat_map(|liker| {
            [true, false].map(|like| Step {
                liker: *liker,
                like,
            })
        })
        .collect();
    // Every sequence of up to four steps, each on a post of its own.
    let mut sequences: Vec<Vec<Step>> = vec![vec![]];
    for _ in 0..4 {
        let longer: Vec<Vec<Step>> = sequences
            .iter()
            .filter(|sequence| sequence.len() == sequences.last().map_or(0, Vec::len))
            .flat_map(|sequence| {
                steps.iter().map(move |step| {
                    let mut next = sequence.clone();
                    next.push(*step);
                    next
                })
            })
            .collect();
        sequences.extend(longer);
    }
    assert_eq!(sequences.len(), 1 + 4 + 16 + 64 + 256);
    for (n, sequence) in sequences.iter().enumerate() {
        let seed = u32::try_from(n).unwrap_or(u32::MAX);
        let post = ContentId::of(&seed.to_be_bytes());
        TestPosts::publish(&site.pool, post, quill).await;
        for step in sequence {
            let reply = if step.like {
                site.like(step.liker, post).await
            } else {
                site.unlike(step.liker, post).await
            };
            assert!(reply.status.is_success(), "{sequence:?}: {:#}", reply.body);
        }
        let mut expected = Vec::new();
        for liker in likers {
            let last = sequence.iter().rev().find(|step| step.liker == liker);
            let likes = last.is_some_and(|step| step.like);
            assert_eq!(site.liked(liker, &[post]).await, [likes], "{sequence:?}");
            if likes {
                expected.push(liker);
            }
        }
        let (total, accounts) = site.walk_likers(quill, post, 50).await;
        assert_eq!(total, expected.len() as u64, "{sequence:?}");
        let mut accounts = accounts;
        accounts.sort();
        let mut expected: Vec<String> = expected.into_iter().map(id).collect();
        expected.sort();
        assert_eq!(accounts, expected, "{sequence:?}");
    }
    site.assert_like_totals_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn a_like_is_of_a_story_or_of_a_post_and_each_has_its_own_routes(pool: PgPool) {
    let (site, quills) = with_post(pool).await;
    let (quill, moss, wren) = (account(QUILL), account(MOSS), account(WREN));
    let shown = story(1);
    TestStories::publish(&site.pool, shown, quill).await;
    let liked = json!({"story_id": shown.to_text(), "liked": true});
    for _ in 0..2 {
        let reply = site.like_story(moss, shown).await;
        assert_eq!(reply.assert_status(StatusCode::OK), &liked);
    }
    site.like(moss, quills).await.assert_status(StatusCode::OK);

    // Each route answers for its own kind alone.
    let listed = json!({"story_ids": [shown.to_text()], "next_cursor": null});
    assert_eq!(site.stories("GET", moss, "").await.body, listed);
    assert_eq!(site.liked(moss, &[shown, quills]).await, [false, true]);
    site.like(moss, shown)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    site.like_story(moss, quills)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "story_not_found");
    let of_post = format!("/{}", quills.to_text());
    for reply in [
        site.unlike(moss, shown).await,
        site.stories("DELETE", moss, &of_post).await,
    ] {
        reply.assert_status(StatusCode::NO_CONTENT);
    }
    assert_eq!(site.stories("GET", moss, "").await.body, listed);
    assert_eq!(site.liked(moss, &[quills]).await, [true]);

    // Its author alone reads who.
    let page = json!({"story_id": shown.to_text(), "total": 1,
                      "accounts": [{"account": id(moss)}], "next_cursor": null});
    assert_eq!(site.story_likers(quill, shown).await.body, page);
    for caller in [moss, wren] {
        site.story_likers(caller, shown)
            .await
            .assert_refused(StatusCode::NOT_FOUND, "story_not_found");
    }
    site.stories("PUT", moss, "/nope")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");

    // Both kinds in the exports, each with a name of its own.
    let given = site.export(moss).await;
    for record in [
        json!({"kind": "story_like", "data": {"story_id": shown.to_text()}}),
        json!({"kind": "post_like", "data": {"post_id": quills.to_text()}}),
    ] {
        assert!(given.contains(&record), "{record} not in {given:?}");
    }
    assert_eq!(given.len(), 2, "{given:?}");
    let received = site.export(quill).await;
    for record in [
        json!({"kind": "story_like_received",
               "data": {"story_id": shown.to_text(), "account": id(moss)}}),
        json!({"kind": "like_received",
               "data": {"post_id": quills.to_text(), "account": id(moss)}}),
    ] {
        assert!(received.contains(&record), "{record} not in {received:?}");
    }
    assert_eq!(received.len(), 2, "{received:?}");

    // Taken back, and refused after a block.
    let rest = format!("/{}", shown.to_text());
    let back = site.stories("DELETE", moss, &rest).await;
    back.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.liked_stories(moss).await, json!([]));
    assert_eq!(site.story_likers(quill, shown).await.body["total"], 0);
    site.block(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);
    site.like_story(moss, shown)
        .await
        .assert_refused(StatusCode::CONFLICT, "like_not_allowed");
    site.assert_like_totals_match_rows().await;
}

#[sqlx::test(migrations = false)]
async fn the_caller_walks_the_live_stories_it_likes(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss, wren) = (account(QUILL), account(MOSS), account(WREN));
    // More than one page, by two accounts, one of which goes.
    let mut stories: Vec<ContentId> = (0..130).map(story).collect();
    stories.sort_by_key(ContentId::to_text);
    for (n, story) in stories.iter().enumerate() {
        let author = if n % 10 == 0 { wren } else { quill };
        TestStories::publish(&site.pool, *story, author).await;
        let reply = site.like_story(moss, *story).await;
        reply.assert_status(StatusCode::OK);
    }
    TestStories::end(&site.pool, stories[1], quill).await;
    TestStanding::add(&site.pool, wren).await;
    TestStanding::delete(&site.pool, wren).await;

    let first = site.stories("GET", moss, "").await;
    let cursor = first
        .next_cursor()
        .unwrap_or_else(|| panic!("no cursor: {:#}", first.body));
    let rest = format!("?cursor={cursor}");
    let second = site.stories("GET", moss, &rest).await;
    assert_eq!(second.next_cursor(), None, "{:#}", second.body);
    let mut walked = Vec::new();
    for page in [&first, &second] {
        let ids = page.assert_status(StatusCode::OK)["story_ids"].as_array();
        walked.extend(ids.into_iter().flatten().cloned());
    }
    let live = stories.iter().enumerate();
    let live = live.filter(|(n, _)| n % 10 != 0 && *n != 1);
    let expected: Vec<_> = live.map(|(_, story)| json!(story.to_text())).collect();
    assert_eq!(walked, expected);

    for (query, code) in [
        ("cursor=nope", "invalid_cursor"),
        ("limit=1", "malformed"),
        ("story_ids=x", "malformed"),
    ] {
        site.stories("GET", moss, &format!("?{query}"))
            .await
            .assert_refused(StatusCode::BAD_REQUEST, code);
    }
}

#[sqlx::test(migrations = false)]
async fn the_likes_of_a_story_go_with_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss) = (account(QUILL), account(MOSS));
    let (over, kept) = (story(1), story(2));
    for story in [over, kept] {
        TestStories::publish(&site.pool, story, quill).await;
        let reply = site.like_story(moss, story).await;
        reply.assert_status(StatusCode::OK);
    }
    TestStories::end(&site.pool, over, quill).await;
    // At once for every answer, and from the tables with the event.
    assert_eq!(site.liked_stories(moss).await, json!([kept.to_text()]));
    for reply in [
        site.story_likers(quill, over).await,
        site.like_story(moss, over).await,
    ] {
        reply.assert_refused(StatusCode::NOT_FOUND, "story_not_found");
    }
    assert_eq!(site.like_rows(over).await, (1, 1));
    site.run_outbox().await;
    assert_eq!(site.like_rows(over).await, (0, 0));
    assert_eq!(site.like_rows(kept).await, (1, 1));
}

#[sqlx::test(migrations = false)]
async fn a_story_of_a_private_project_has_its_likes_among_the_members(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss, wren) = (account(QUILL), account(MOSS), account(WREN));
    let inside = story(1);
    TestStories::publish_in(&site.pool, inside, quill, Some(PROJECT)).await;
    let all = "UPDATE test_pages.pages SET members = ARRAY[
                   decode(repeat('01', 16), 'hex'), decode(repeat('02', 16), 'hex')]";
    TestPages::run(&site.pool, all).await;

    let reply = site.like_story(moss, inside).await;
    reply.assert_status(StatusCode::OK);
    assert_eq!(site.liked_stories(moss).await, json!([inside.to_text()]));
    assert_eq!(site.story_likers(quill, inside).await.body["total"], 1);
    let received = json!({"kind": "story_like_received",
                          "data": {"story_id": inside.to_text(), "account": id(moss)}});
    assert_eq!(site.export(quill).await, [received]);

    // Nobody else learns that it exists.
    let outside = site.like_story(wren, inside).await;
    outside.assert_refused(StatusCode::NOT_FOUND, "story_not_found");
    assert_eq!(outside, site.like_story(wren, story(2)).await);

    // Both leave: neither reads the like, and each may still take it back.
    TestPages::run(&site.pool, "UPDATE test_pages.pages SET members = NULL").await;
    assert_eq!(site.liked_stories(moss).await, json!([]));
    for reply in [
        site.like_story(moss, inside).await,
        site.story_likers(quill, inside).await,
    ] {
        reply.assert_refused(StatusCode::NOT_FOUND, "story_not_found");
    }
    assert!(site.export(quill).await.is_empty());
    let given = json!({"kind": "story_like", "data": {"story_id": inside.to_text()}});
    assert_eq!(site.export(moss).await, [given]);
    let rest = format!("/{}", inside.to_text());
    let back = site.stories("DELETE", moss, &rest).await;
    back.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.like_rows(inside).await.0, 0);
}
