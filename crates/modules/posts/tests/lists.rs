//! A creator's posts and the following feed: the order, cursors under
//! inserts and deletes, follows and unfollows, new posts, forged cursors
//! and marks, and withheld posts.

use crate::common;

use std::collections::HashSet;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use ws_protocol::AccountId;

/// Publishes a post of `creator` with the clock moved to `at`, and returns
/// its id.
async fn publish_at(site: &Site, creator: &Creator, text: &str, at: u64) -> String {
    site.set_clock(at).await;
    let envelope = creator.post_at(&[text], at);
    site.publish(creator, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    post_id(&envelope)
}

#[track_caller]
fn assert_no_repeats(ids: &[String]) {
    let unique: HashSet<&String> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len(), "a post came twice: {ids:?}");
}

fn reversed(ids: &[String]) -> Vec<String> {
    ids.iter().rev().cloned().collect()
}

/// The hub's current mark, from the first page of a reader who follows
/// nobody.
async fn hub_mark(site: &Site) -> String {
    site.feed(account(99), "")
        .await
        .text("mark")
        .unwrap_or_else(|| panic!("no mark"))
}

/// A walk of the feed as an app sees it.
#[derive(Debug)]
struct Walk {
    /// Every post, in order.
    posts: Vec<String>,
    /// The posts the answers called new.
    new: Vec<String>,
    /// Where the app draws "you have seen everything new": after this many
    /// posts. `None` without `since`.
    marker: Option<usize>,
    /// The mark of the first page.
    mark: String,
}

/// Walks the whole feed of `reader` in pages of `limit`, with `since` on
/// every page if it is given, and checks on the way that the new posts are
/// a prefix and `caught_up` turns true once and stays.
async fn walk(site: &Site, reader: AccountId, since: Option<&str>, limit: u32) -> Walk {
    let since = since
        .map(|mark| format!("&since={mark}"))
        .unwrap_or_default();
    let mut walk = Walk {
        posts: Vec::new(),
        new: Vec::new(),
        marker: None,
        mark: String::new(),
    };
    let mut cursor: Option<String> = None;
    for _ in 0..100 {
        let mut query = format!("limit={limit}{since}");
        if let Some(cursor) = &cursor {
            query.push_str(&format!("&cursor={cursor}"));
        }
        let reply = site.feed(reader, &query).await;
        let ids = reply.post_ids();
        let body = &reply.body;
        if cursor.is_none() {
            walk.mark = reply.text("mark").unwrap_or_else(|| panic!("{body:#}"));
        } else {
            assert!(body["mark"].is_null(), "{body:#}");
        }
        if since.is_empty() {
            assert!(body["new_posts"].is_null(), "{body:#}");
            assert!(body["caught_up"].is_null(), "{body:#}");
        } else {
            let new = usize::try_from(body["new_posts"].as_u64().unwrap_or(u64::MAX))
                .unwrap_or(usize::MAX);
            let caught_up = body["caught_up"]
                .as_bool()
                .unwrap_or_else(|| panic!("{body:#}"));
            assert!(new <= ids.len(), "{body:#}");
            if new < ids.len() {
                assert!(caught_up, "an old post came before the walk caught up");
            }
            if walk.marker.is_some() {
                assert_eq!(new, 0, "a new post after the marker");
                assert!(caught_up, "caught_up turned false again");
            } else {
                // Before the marker, every post so far was new.
                assert_eq!(walk.new.len(), walk.posts.len());
                if caught_up {
                    walk.marker = Some(walk.posts.len() + new);
                }
            }
            walk.new.extend(ids[..new].iter().cloned());
        }
        walk.posts.extend(ids);
        cursor = reply.text("next_cursor");
        if cursor.is_none() {
            if !since.is_empty() {
                assert!(walk.marker.is_some(), "the walk ended without catching up");
            }
            return walk;
        }
    }
    panic!("the walk did not end within 100 pages: {walk:?}");
}

#[sqlx::test(migrations = false)]
async fn a_creators_posts_are_newest_first_and_published_later_first_within_a_second(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let old = publish_at(&site, &quill, "Old.", START).await;
    // Posts of one second whose ids go up and down: the post id decides
    // nothing, the order of publication does. A signature differs from run
    // to run and so does a post id, so the test sorts the posts by id and
    // publishes them in an order that is neither that one nor its reverse.
    let mut by_id: Vec<Vec<u8>> = (0..6)
        .map(|i| quill.post_at(&[&format!("Same second {i}.")], START + 10))
        .collect();
    by_id.sort_unstable_by_key(|envelope| post_id(envelope));
    site.set_clock(START + 10).await;
    let mut same: Vec<String> = Vec::new();
    for place in [2, 0, 5, 1, 4, 3] {
        site.publish(&quill, &by_id[place])
            .await
            .assert_status(StatusCode::CREATED);
        same.push(post_id(&by_id[place]));
    }
    publish_at(&site, &wren, "Not quill's.", START + 20).await;
    let new = publish_at(&site, &quill, "New.", START + 30).await;

    let mut expected = vec![new];
    expected.extend(reversed(&same));
    expected.push(old);

    let reply = site.account_page(quill.account, "").await;
    assert_eq!(reply.post_ids(), expected);
    assert_eq!(reply.body["rule"], "newest_first");
    assert!(reply.body["next_cursor"].is_null());
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    // A page carries no key standing.
    assert!(reply.body.get("keys").is_none());

    for limit in [1, 2, 3, 6, 50] {
        assert_eq!(
            site.walk_account(quill.account, limit).await,
            expected,
            "{limit}"
        );
    }
    // An account without posts, and an id no account has, read the same.
    let empty = site.account_page(account(9), "").await;
    assert!(empty.post_ids().is_empty());
}

#[sqlx::test(migrations = false)]
async fn a_walk_never_skips_or_repeats_under_inserts_and_deletes(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let mut ids = Vec::new();
    for i in 0..6 {
        ids.push(publish_at(&site, &quill, &format!("Post {i}."), START + i).await);
    }
    // Newest first: ids[5] .. ids[0].
    let first = site.account_page(quill.account, "limit=2").await;
    assert_eq!(first.post_ids(), [ids[5].clone(), ids[4].clone()]);
    let cursor = first.text("next_cursor").unwrap_or_default();

    // While the walk goes on: a new post above the cursor, a deletion of a
    // post already shown, and a deletion of one not yet reached.
    let newer = publish_at(&site, &quill, "Newer.", START + 100).await;
    site.delete(quill.account, &ids[4])
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.delete(quill.account, &ids[2])
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let mut walked = first.post_ids();
    let mut next = Some(cursor);
    while let Some(cursor) = next {
        let reply = site
            .account_page(quill.account, &format!("limit=2&cursor={cursor}"))
            .await;
        walked.extend(reply.post_ids());
        next = reply.text("next_cursor");
    }
    assert_no_repeats(&walked);
    assert_eq!(
        walked,
        [
            ids[5].clone(),
            ids[4].clone(),
            ids[3].clone(),
            ids[1].clone(),
            ids[0].clone()
        ]
    );
    assert!(!walked.contains(&newer));
    // A fresh walk shows the new post and not the deleted ones.
    assert_eq!(
        site.walk_account(quill.account, 2).await,
        [
            newer,
            ids[5].clone(),
            ids[3].clone(),
            ids[1].clone(),
            ids[0].clone()
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn a_walk_through_one_second_shows_every_post_once(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let mut ids = Vec::new();
    for i in 0..7 {
        ids.push(publish_at(&site, &quill, &format!("Tie {i}."), START).await);
    }
    // Posts of the same second published during the walk come above it,
    // whatever their ids, so the walk shows each earlier post once and
    // none of the new ones.
    let first = site.account_page(quill.account, "limit=3").await;
    let mut walked = first.post_ids();
    let mut inserted = Vec::new();
    for i in 0..4 {
        inserted.push(publish_at(&site, &quill, &format!("Late tie {i}."), START).await);
    }
    let mut next = first.text("next_cursor");
    while let Some(cursor) = next {
        let reply = site
            .account_page(quill.account, &format!("limit=3&cursor={cursor}"))
            .await;
        walked.extend(reply.post_ids());
        next = reply.text("next_cursor");
    }
    assert_no_repeats(&walked);
    assert_eq!(walked, reversed(&ids));
    let mut all = ids.clone();
    all.extend(inserted);
    assert_eq!(site.walk_account(quill.account, 3).await, reversed(&all));
}

#[sqlx::test(migrations = false)]
async fn a_creators_list_refuses_bad_queries(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    for i in 0..3 {
        publish_at(&site, &quill, &format!("Post {i}."), START + i).await;
    }
    let feed = site.feed(reader, "limit=1").await;
    let feed_cursor = feed.text("next_cursor").unwrap_or_default();
    let mark = feed.text("mark").unwrap_or_default();
    let account_cursor = site
        .account_page(quill.account, "limit=1")
        .await
        .text("next_cursor")
        .unwrap_or_default();
    assert_eq!(account_cursor.len(), 18);

    for (query, code) in [
        (format!("cursor={feed_cursor}"), "invalid_cursor"),
        (format!("cursor={mark}"), "invalid_cursor"),
        ("cursor=00".to_owned(), "invalid_cursor"),
        (format!("cursor=01{:016x}", u64::MAX), "invalid_cursor"),
        (format!("cursor=01{:016X}", 0xab), "invalid_cursor"),
        ("limit=0".to_owned(), "invalid_limit"),
        ("limit=51".to_owned(), "invalid_limit"),
        ("limit=x".to_owned(), "invalid_limit"),
        ("limit=1&limit=2".to_owned(), "malformed"),
        ("since=1".to_owned(), "malformed"),
        ("%zz".to_owned(), "malformed"),
    ] {
        site.account_page(quill.account, &query)
            .await
            .assert_refused(StatusCode::BAD_REQUEST, code);
    }
    site.call("GET", "/posts/by-account/abc", None)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.account_page(quill.account, &format!("cursor={account_cursor}&limit=50"))
        .await
        .assert_status(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn the_feed_holds_followed_accounts_only_newest_first(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let stranger = site.creator(account(4), 4).await;
    let me = site.creator(account(3), 3).await;
    site.follow(me.account, quill.account).await;
    site.follow(me.account, wren.account).await;

    let q1 = publish_at(&site, &quill, "Quill one.", START).await;
    let w1 = publish_at(&site, &wren, "Wren one.", START + 1).await;
    let s1 = publish_at(&site, &stranger, "Stranger.", START + 2).await;
    let own = publish_at(&site, &me, "My own.", START + 3).await;
    let q2 = publish_at(&site, &quill, "Quill two.", START + 4).await;

    let reply = site.feed(me.account, "").await;
    assert_eq!(reply.post_ids(), [q2.clone(), w1.clone(), q1.clone()]);
    assert_eq!(reply.body["rule"], "newest_first");
    // Without since, the answer says nothing about new posts.
    assert!(reply.body["new_posts"].is_null());
    assert!(reply.body["caught_up"].is_null());
    assert!(reply.body["next_cursor"].is_null());
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    assert!(!reply.post_ids().contains(&own));
    assert!(!reply.post_ids().contains(&s1));

    // An unfollow takes the account's posts out, a follow brings them in.
    site.unfollow(me.account, wren.account).await;
    site.follow(me.account, stranger.account).await;
    assert_eq!(
        site.feed(me.account, "").await.post_ids(),
        [q2.clone(), s1.clone(), q1.clone()]
    );
    // A reader who follows nobody has an empty feed. Its mark is the
    // hub's, not the reader's, and with since it is caught up.
    let empty = site.feed(account(9), "").await;
    assert!(empty.post_ids().is_empty());
    assert_eq!(empty.body["mark"], reply.body["mark"]);
    let since = site.feed(account(9), "since=030000000000000000").await;
    assert!(since.post_ids().is_empty());
    assert_eq!(since.body["new_posts"], 0);
    assert_eq!(since.body["caught_up"], true);
}

#[sqlx::test(migrations = false)]
async fn an_unfollow_between_pages_drops_the_accounts_later_posts(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    site.follow(reader, wren.account).await;
    let mut quills = Vec::new();
    let mut wrens = Vec::new();
    for i in 0..4 {
        quills.push(publish_at(&site, &quill, &format!("Q{i}."), START + 2 * i).await);
        wrens.push(publish_at(&site, &wren, &format!("W{i}."), START + 2 * i + 1).await);
    }
    // Newest first: W3 Q3 W2 Q2 W1 Q1 W0 Q0.
    let first = site.feed(reader, "limit=3").await;
    assert_eq!(
        first.post_ids(),
        [wrens[3].clone(), quills[3].clone(), wrens[2].clone()]
    );
    // Unfollowing wren mid-walk drops wren's older posts.
    site.unfollow(reader, wren.account).await;
    let cursor = first.text("next_cursor").unwrap_or_default();
    let second = site.feed(reader, &format!("limit=3&cursor={cursor}")).await;
    assert_eq!(
        second.post_ids(),
        [quills[2].clone(), quills[1].clone(), quills[0].clone()]
    );
    assert!(second.body["next_cursor"].is_null());
}

/// S8: a follow between two pages of a walk. The walk shows each post of
/// the accounts followed when its page was read, at its place. A post of
/// the newly followed account above the walk's place is not on this walk,
/// and it is not new on the next walk, whose mark came after it.
#[sqlx::test(migrations = false)]
async fn a_follow_between_pages_shows_the_new_accounts_posts_below_the_place_only(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    let q1 = publish_at(&site, &quill, "Q1.", START).await;
    let w0 = publish_at(&site, &wren, "W0, before the mark.", START + 1).await;
    let mark = walk(&site, reader, None, 20).await.mark;
    let q2 = publish_at(&site, &quill, "Q2.", START + 2).await;
    let q3 = publish_at(&site, &quill, "Q3.", START + 3).await;
    // Above Q3 by the order, between the old and the new mark by number.
    let w1 = publish_at(&site, &wren, "W1.", START + 4).await;
    let q4 = publish_at(&site, &quill, "Q4.", START + 5).await;

    let first = site.feed(reader, &format!("since={mark}&limit=2")).await;
    assert_eq!(first.post_ids(), [q4.clone(), q3.clone()]);
    assert_eq!(first.body["new_posts"], 2);
    assert_eq!(first.body["caught_up"], false);
    let new_mark = first.text("mark").unwrap_or_default();
    site.follow(reader, wren.account).await;
    let cursor = first.text("next_cursor").unwrap_or_default();
    let second = site
        .feed(reader, &format!("since={mark}&limit=2&cursor={cursor}"))
        .await;
    // W0 is below the place, so it shows, and it is not new. W1 is above.
    assert_eq!(second.post_ids(), [q2.clone(), w0.clone()]);
    assert_eq!(second.body["new_posts"], 1);
    assert_eq!(second.body["caught_up"], true);
    let cursor = second.text("next_cursor").unwrap_or_default();
    let third = site
        .feed(reader, &format!("since={mark}&limit=2&cursor={cursor}"))
        .await;
    assert_eq!(third.post_ids(), std::slice::from_ref(&q1));
    assert!(third.body["next_cursor"].is_null());

    // The next walk from the new mark shows W1 at its place, not new.
    let next = walk(&site, reader, Some(&new_mark), 2).await;
    assert_eq!(next.posts, [q4, w1, q3, q2, w0, q1]);
    assert!(next.new.is_empty());
    assert_eq!(next.marker, Some(0));
}

/// A follow and an unfollow between two walks: the posts of a newly
/// followed account published before the mark show at their places and
/// are not new, its later posts are new, and an unfollowed account's posts
/// are gone, new ones included.
#[sqlx::test(migrations = false)]
async fn a_follow_and_an_unfollow_between_two_walks(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let lark = site.creator(account(4), 4).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    site.follow(reader, lark.account).await;
    let q1 = publish_at(&site, &quill, "Quill one.", START).await;
    let w1 = publish_at(&site, &wren, "Wren one.", START + 1).await;
    publish_at(&site, &lark, "Lark one.", START + 2).await;
    let mark = walk(&site, reader, None, 20).await.mark;

    site.follow(reader, wren.account).await;
    site.unfollow(reader, lark.account).await;
    publish_at(&site, &lark, "Lark two.", START + 3).await;
    for limit in [1, 20] {
        let next = walk(&site, reader, Some(&mark), limit).await;
        assert_eq!(next.posts, [w1.clone(), q1.clone()], "{limit}");
        assert!(next.new.is_empty(), "{limit}");
        assert_eq!(next.marker, Some(0), "{limit}");
    }
    let w2 = publish_at(&site, &wren, "Wren two.", START + 4).await;
    for limit in [1, 20] {
        let next = walk(&site, reader, Some(&mark), limit).await;
        assert_eq!(next.posts, [w2.clone(), w1.clone(), q1.clone()], "{limit}");
        assert_eq!(next.new, std::slice::from_ref(&w2), "{limit}");
        assert_eq!(next.marker, Some(1), "{limit}");
    }
}

#[sqlx::test(migrations = false)]
async fn new_posts_come_first_and_the_marker_falls_after_the_last(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    let mut old = Vec::new();
    for i in 0..3 {
        old.push(publish_at(&site, &quill, &format!("Old {i}."), START + i).await);
    }
    let seen = walk(&site, reader, None, 20).await;
    assert_eq!(seen.posts, reversed(&old));
    let mark = seen.mark;

    // Nothing new yet: the same posts, none new, the marker at the top, and
    // the same mark.
    for limit in [1, 2, 20] {
        let none = walk(&site, reader, Some(&mark), limit).await;
        assert_eq!(none.posts, reversed(&old), "{limit}");
        assert!(none.new.is_empty(), "{limit}");
        assert_eq!(none.marker, Some(0), "{limit}");
        assert_eq!(none.mark, mark, "{limit}");
    }

    // Two new posts, in the same second as the last old one.
    let n1 = publish_at(&site, &quill, "New 1.", START + 2).await;
    let n2 = publish_at(&site, &quill, "New 2.", START + 2).await;
    let mut all = old.clone();
    all.extend([n1.clone(), n2.clone()]);
    for limit in [1, 2, 3, 20] {
        let next = walk(&site, reader, Some(&mark), limit).await;
        assert_eq!(next.posts, reversed(&all), "{limit}");
        assert_eq!(next.new, [n2.clone(), n1.clone()], "{limit}");
        assert_eq!(next.marker, Some(2), "{limit}");
        assert_ne!(next.mark, mark, "{limit}");
    }

    // A page that ends with the last new post: caught up, the marker at its
    // end, and the next page with the same cursor holds the old posts.
    let page = site.feed(reader, &format!("since={mark}&limit=2")).await;
    assert_eq!(page.post_ids(), [n2.clone(), n1.clone()]);
    assert_eq!(page.body["new_posts"], 2);
    assert_eq!(page.body["caught_up"], true);
    let new_mark = page.text("mark").unwrap_or_default();
    let cursor = page.text("next_cursor").unwrap_or_default();
    // A post published during the walk is not on it, but new next time.
    let n3 = publish_at(&site, &quill, "New 3.", START + 3).await;
    let page = site
        .feed(reader, &format!("since={mark}&limit=20&cursor={cursor}"))
        .await;
    assert_eq!(page.post_ids(), reversed(&old));
    assert_eq!(page.body["new_posts"], 0);
    assert_eq!(page.body["caught_up"], true);
    let next = walk(&site, reader, Some(&new_mark), 1).await;
    assert_eq!(next.new, std::slice::from_ref(&n3));
    assert_eq!(next.posts.len(), 6);
}

#[sqlx::test(migrations = false)]
async fn a_later_post_of_the_same_second_with_a_smaller_id_is_new_and_on_top(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    // Two posts of one second. A signature differs from run to run and so
    // does a post id, so the test publishes the post with the larger id
    // first and the one whose id sorts below it second.
    let mut pair = [
        quill.post_at(&["Same second 0."], START),
        quill.post_at(&["Same second 1."], START),
    ];
    pair.sort_unstable_by_key(|envelope| post_id(envelope));
    let [smaller, larger] = pair;
    site.set_clock(START).await;
    site.publish(&quill, &larger)
        .await
        .assert_status(StatusCode::CREATED);
    let first = post_id(&larger);
    let mark = walk(&site, reader, None, 20).await.mark;

    site.publish(&quill, &smaller)
        .await
        .assert_status(StatusCode::CREATED);
    for limit in [1, 20] {
        let next = walk(&site, reader, Some(&mark), limit).await;
        assert_eq!(next.posts, [post_id(&smaller), first.clone()], "{limit}");
        assert_eq!(next.new, [post_id(&smaller)], "{limit}");
        assert_eq!(next.marker, Some(1), "{limit}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_deletion_between_pages_and_between_walks(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    let q1 = publish_at(&site, &quill, "One.", START).await;
    let q2 = publish_at(&site, &quill, "Two.", START + 1).await;
    let mark = walk(&site, reader, None, 20).await.mark;
    let q3 = publish_at(&site, &quill, "Three.", START + 2).await;
    let q4 = publish_at(&site, &quill, "Four.", START + 3).await;
    let q5 = publish_at(&site, &quill, "Five.", START + 4).await;

    // Between pages: the first page shows Q5, then Q4 (new) and Q1 (old)
    // are deleted. The walk goes on to Q3, still new, and Q2.
    let first = site.feed(reader, &format!("since={mark}&limit=1")).await;
    assert_eq!(first.post_ids(), std::slice::from_ref(&q5));
    for id in [&q4, &q1] {
        site.delete(quill.account, id)
            .await
            .assert_status(StatusCode::NO_CONTENT);
    }
    let cursor = first.text("next_cursor").unwrap_or_default();
    let second = site
        .feed(reader, &format!("since={mark}&limit=1&cursor={cursor}"))
        .await;
    assert_eq!(second.post_ids(), std::slice::from_ref(&q3));
    assert_eq!(second.body["new_posts"], 1);
    assert_eq!(second.body["caught_up"], true);
    let cursor = second.text("next_cursor").unwrap_or_default();
    let third = site
        .feed(reader, &format!("since={mark}&limit=1&cursor={cursor}"))
        .await;
    assert_eq!(third.post_ids(), std::slice::from_ref(&q2));
    assert!(third.body["next_cursor"].is_null());

    // Between walks: the deleted posts are in no walk.
    for limit in [1, 20] {
        let next = walk(&site, reader, Some(&mark), limit).await;
        assert_eq!(next.posts, [q5.clone(), q3.clone(), q2.clone()], "{limit}");
        assert_eq!(next.new, [q5.clone(), q3.clone()], "{limit}");
        assert_eq!(next.marker, Some(2), "{limit}");
    }
}

/// S9: a mark from the future means nothing is new, and it never lets a
/// walk show a post published after the walk began.
#[sqlx::test(migrations = false)]
async fn a_mark_from_the_future_makes_nothing_new_and_shows_nothing_twice(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    let mut old = Vec::new();
    for i in 0..3 {
        old.push(publish_at(&site, &quill, &format!("Old {i}."), START + i).await);
    }
    let future = format!("03{:016x}", 100);

    // The first page holds no new post, and the walk is caught up at once.
    let first = site.feed(reader, &format!("since={future}&limit=1")).await;
    assert_eq!(first.post_ids(), [old[2].clone()]);
    assert_eq!(first.body["new_posts"], 0);
    assert_eq!(first.body["caught_up"], true);
    let mark = first.text("mark").unwrap_or_default();
    assert_eq!(mark, format!("03{:016x}", 3));
    let cursor = first.text("next_cursor").unwrap_or_default();

    // A publication, then the continuation with the same future mark: it
    // goes on below the place, and the new post is not on it.
    let n = publish_at(&site, &quill, "Published during the walk.", START + 5).await;
    let mut rest = Vec::new();
    let mut cursor = Some(cursor);
    // At most one page per post, so a walk that went back up fails here.
    for _ in 0..4 {
        let Some(at) = cursor.take() else { break };
        let page = site
            .feed(reader, &format!("since={future}&limit=1&cursor={at}"))
            .await;
        assert_eq!(page.body["new_posts"], 0);
        assert_eq!(page.body["caught_up"], true);
        rest.extend(page.post_ids());
        cursor = page.text("next_cursor");
    }
    assert_eq!(rest, [old[1].clone(), old[0].clone()]);

    // The next walk from the returned mark: the post is new there, once.
    let next = walk(&site, reader, Some(&mark), 1).await;
    assert_eq!(
        next.posts,
        [n.clone(), old[2].clone(), old[1].clone(), old[0].clone()]
    );
    assert_eq!(next.new, [n]);

    // An empty feed with a future mark: no posts, no cursor, caught up.
    let empty = site.feed(account(9), &format!("since={future}")).await;
    assert!(empty.post_ids().is_empty());
    assert!(empty.body["next_cursor"].is_null());
    assert_eq!(empty.body["caught_up"], true);
}

#[sqlx::test(migrations = false)]
async fn forged_cursors_and_marks_reveal_and_hide_nothing(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    let mut ids = Vec::new();
    for i in 0..3 {
        ids.push(publish_at(&site, &quill, &format!("Post {i}."), START + i).await);
    }
    let all = reversed(&ids);
    let largest = format!("{:016x}", i64::MAX);
    let zero = "0".repeat(16);

    // Any mark leaves the posts alone: zero makes all of them new, the
    // largest and one from the future none.
    for (mark, new) in [
        (format!("03{zero}"), all.clone()),
        (format!("03{:016x}", 1), all[..2].to_vec()),
        (format!("03{:016x}", 1000), Vec::new()),
        (format!("03{largest}"), Vec::new()),
    ] {
        for limit in [1, 50] {
            let walked = walk(&site, reader, Some(&mark), limit).await;
            assert_eq!(walked.posts, all, "{mark} {limit}");
            assert_eq!(walked.new, new, "{mark} {limit}");
        }
    }

    // A feed cursor at the largest place starts at the top, one from the
    // future too, and one at zero is below every post.
    for (cursor, expected) in [
        (format!("02{largest}"), all.clone()),
        (format!("02{:016x}", 1000), all.clone()),
        (format!("02{:016x}", 2), all[2..].to_vec()),
        (format!("02{zero}"), Vec::new()),
    ] {
        for since in ["", "&since=030000000000000000"] {
            let page = site
                .feed(reader, &format!("cursor={cursor}&limit=50{since}"))
                .await;
            assert_eq!(page.post_ids(), expected, "{cursor}");
            assert!(page.body["mark"].is_null());
            assert!(page.body["next_cursor"].is_null());
        }
    }
    // Every cursor and mark an answer gives at the edges is accepted again.
    for start in [format!("cursor=02{largest}"), format!("since=03{largest}")] {
        let mut query = format!("{start}&limit=1");
        for _ in 0..10 {
            let reply = site.feed(reader, &query).await;
            reply.assert_status(StatusCode::OK);
            if let Some(mark) = reply.text("mark") {
                site.feed(reader, &format!("since={mark}"))
                    .await
                    .assert_status(StatusCode::OK);
            }
            match reply.text("next_cursor") {
                Some(next) => query = format!("cursor={next}&limit=1"),
                None => break,
            }
        }
    }
    // A creator's cursor at the largest place and at zero.
    let reply = site
        .account_page(quill.account, &format!("cursor=01{largest}&limit=1"))
        .await;
    assert_eq!(reply.post_ids(), [all[0].clone()]);
    let next = reply.text("next_cursor").unwrap_or_default();
    site.account_page(quill.account, &format!("cursor={next}"))
        .await
        .assert_status(StatusCode::OK);
    let bottom = site
        .account_page(quill.account, &format!("cursor=01{zero}"))
        .await;
    assert!(bottom.post_ids().is_empty());
}

#[sqlx::test(migrations = false)]
async fn the_feed_refuses_bad_queries(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    for i in 0..2 {
        publish_at(&site, &quill, &format!("Post {i}."), START + i).await;
    }
    let page = site.feed(reader, "limit=1").await;
    let cursor = page.text("next_cursor").unwrap_or_default();
    let mark = page.text("mark").unwrap_or_default();
    assert_eq!((cursor.len(), mark.len()), (18, 18));
    let account_cursor = site
        .account_page(quill.account, "limit=1")
        .await
        .text("next_cursor")
        .unwrap_or_default();

    for (query, code) in [
        (format!("cursor={mark}"), "invalid_cursor"),
        (format!("cursor={account_cursor}"), "invalid_cursor"),
        (format!("since={cursor}"), "invalid_cursor"),
        (format!("since={account_cursor}"), "invalid_cursor"),
        (format!("since=03{:016x}", u64::MAX), "invalid_cursor"),
        (format!("cursor=02{:016x}", 1u64 << 63), "invalid_cursor"),
        ("limit=0".to_owned(), "invalid_limit"),
        ("other=1".to_owned(), "malformed"),
        (format!("cursor={cursor}&cursor={cursor}"), "malformed"),
        (format!("since={mark}&since={mark}"), "malformed"),
    ] {
        site.feed(reader, &query)
            .await
            .assert_refused(StatusCode::BAD_REQUEST, code);
    }
    // A cursor and since go together.
    site.feed(reader, &format!("cursor={cursor}&since={mark}"))
        .await
        .assert_status(StatusCode::OK);
    site.call("GET", "/posts/feed", None)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}

/// Every page of a walk, as the bodies the routes answered: a creator's
/// posts without a signature if `reader` is `None`, else the feed of
/// `reader`, with `since` on every page if it is given.
async fn walk_bodies(
    site: &Site,
    account: AccountId,
    reader: Option<AccountId>,
    since: Option<&str>,
    limit: u32,
) -> Vec<serde_json::Value> {
    let mut bodies = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut query = format!("limit={limit}");
        if let Some(cursor) = &cursor {
            query.push_str(&format!("&cursor={cursor}"));
        }
        if let Some(since) = since {
            query.push_str(&format!("&since={since}"));
        }
        let reply = match reader {
            None => site.account_page(account, &query).await,
            Some(reader) => site.feed(reader, &query).await,
        };
        reply.assert_status(StatusCode::OK);
        cursor = reply.text("next_cursor");
        bodies.push(reply.body);
        if cursor.is_none() || bodies.len() > 20 {
            return bodies;
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_withheld_post_changes_no_answer(pool: PgPool) {
    let site = Site::start(pool).await;
    let everyone = account(90);
    // Four creators with six posts each, one second apart, and one more
    // post signed by a second key, at a place of its own in each list,
    // newest first: the first, the third, the fourth (right after a page
    // of three) and the last. Marks taken along the way serve as `since`,
    // so that a withheld post is also the first new post, or the last old
    // one.
    let places: [(u8, usize); 4] = [(1, 0), (2, 2), (3, 3), (4, 6)];
    let mut withheld = Vec::new();
    let mut lists = Vec::new();
    let mut marks = vec![format!("03{:016x}", 0)];
    let mut at = START;
    for (seed, place) in places {
        let creator = site.creator(account(seed), seed).await;
        let second = Creator {
            account: creator.account,
            key: device_key(seed + 50),
        };
        site.add_key(second.account, second.key.verifying_key())
            .await;
        // Seven posts, oldest first; the withheld one is `place` from the
        // top.
        for j in 0..7 {
            at += 1;
            if 6 - j == place {
                marks.push(hub_mark(&site).await);
                let id = publish_at(&site, &second, "Withheld.", at).await;
                withheld.push((second.key_id(), creator.account, id, at));
                marks.push(hub_mark(&site).await);
            } else {
                publish_at(&site, &creator, &format!("Post {j}."), at).await;
            }
        }
        let reader = account(seed + 20);
        site.follow(reader, creator.account).await;
        site.follow(everyone, creator.account).await;
        lists.push((creator.account, reader));
    }
    // While its key stands, each post is served.
    for ((creator, _), (_, _, id, _)) in lists.iter().zip(&withheld) {
        assert!(site.walk_account(*creator, 50).await.contains(id));
    }

    async fn answers(
        site: &Site,
        lists: &[(AccountId, AccountId)],
        everyone: AccountId,
        marks: &[String],
    ) -> Vec<Vec<serde_json::Value>> {
        let mut out = Vec::new();
        for limit in [1, 2, 3, 6, 7, 50] {
            for (creator, reader) in lists {
                out.push(walk_bodies(site, *creator, None, None, limit).await);
                out.push(walk_bodies(site, *creator, Some(*reader), None, limit).await);
            }
            if [2, 3, 50].contains(&limit) {
                for mark in marks {
                    out.push(walk_bodies(site, everyone, Some(everyone), Some(mark), limit).await);
                }
            }
            out.push(walk_bodies(site, everyone, Some(everyone), None, limit).await);
        }
        out
    }

    // Revoked at its receipt time, each such post is withheld.
    for (key, _, _, at) in &withheld {
        site.revoke_at(*key, *at).await;
    }
    let with = answers(&site, &lists, everyone, &marks).await;
    for page in with.iter().flatten() {
        for (_, _, id, _) in &withheld {
            assert!(!page.to_string().contains(id.as_str()), "{page:#}");
        }
    }
    // Deleted instead, the answers are the same, byte for byte.
    for (_, account, id, _) in &withheld {
        site.delete(*account, id)
            .await
            .assert_status(StatusCode::NO_CONTENT);
    }
    let without = answers(&site, &lists, everyone, &marks).await;
    assert_eq!(with.len(), without.len());
    for (a, b) in with.iter().zip(&without) {
        assert_eq!(a, b);
    }
}

/// What an answer with a withheld post does not hide: the publication
/// took a sequence number, and the mark of a first feed page is the exact
/// latest number of the whole hub. An empty feed answers mark 0 before any
/// publication, and mark 1 when the only publication is withheld, deleted,
/// or of an account the reader does not follow.
#[sqlx::test(migrations = false)]
async fn the_mark_counts_withheld_deleted_and_unfollowed_publications(pool: PgPool) {
    let site = Site::start(pool).await;
    let reader = account(30);
    let quill = site.creator(account(1), 1).await;
    site.follow(reader, quill.account).await;
    let mark = |n: u64| Some(format!("03{n:016x}"));

    let empty = site.feed(reader, "").await;
    assert!(empty.post_ids().is_empty());
    assert_eq!(empty.text("mark"), mark(0));

    // Withheld: revoked at its receipt time.
    let id = publish_at(&site, &quill, "Withheld.", START).await;
    site.revoke_at(quill.key_id(), START).await;
    let withheld = site.feed(reader, "").await;
    assert!(withheld.post_ids().is_empty());
    assert_eq!(withheld.text("mark"), mark(1));

    // Deleted: the same answer.
    site.delete(quill.account, &id)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.feed(reader, "").await, withheld);

    // A publication of an account the reader does not follow moves the
    // mark the same way.
    let wren = site.creator(account(2), 2).await;
    publish_at(&site, &wren, "Not followed.", START + 1).await;
    let unfollowed = site.feed(reader, "").await;
    assert!(unfollowed.post_ids().is_empty());
    assert_eq!(unfollowed.text("mark"), mark(2));
}
