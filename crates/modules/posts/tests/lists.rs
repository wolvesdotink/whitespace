//! A creator's posts and the following feed: the order, cursors under
//! inserts and deletes, follows and unfollows, and catching up.

mod common;

use std::collections::HashSet;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use ws_protocol::AccountId;

/// Publishes a post of `creator` with the clock at `at`, and returns its id.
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

#[sqlx::test(migrations = false)]
async fn a_creators_posts_are_newest_first_with_ties_broken_by_post_id(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let old = publish_at(&site, &quill, "Old.", START).await;
    let mut same: Vec<String> = Vec::new();
    for i in 0..4 {
        same.push(publish_at(&site, &quill, &format!("Same second {i}."), START + 10).await);
    }
    publish_at(&site, &wren, "Not quill's.", START + 20).await;
    let new = publish_at(&site, &quill, "New.", START + 30).await;

    same.sort_unstable_by(|a, b| b.cmp(a));
    let mut expected = vec![new];
    expected.extend(same);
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
    ids.sort_unstable_by(|a, b| b.cmp(a));
    // Inserts in the same second during the walk: each lands above or below
    // the cursor by its post id, and those below are shown once.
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
    let last_of_first = walked[2].clone();
    let mut expected = ids.clone();
    expected.extend(inserted.into_iter().filter(|id| *id < last_of_first));
    expected[3..].sort_unstable_by(|a, b| b.cmp(a));
    assert_eq!(walked, expected);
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
    let feed_cursor = site
        .feed(reader, "limit=1")
        .await
        .text("next_cursor")
        .unwrap_or_default();
    let account_cursor = site
        .account_page(quill.account, "limit=1")
        .await
        .text("next_cursor")
        .unwrap_or_default();

    for (query, code) in [
        (format!("cursor={feed_cursor}"), "invalid_cursor"),
        ("cursor=00".to_owned(), "invalid_cursor"),
        (
            format!("cursor={}", account_cursor.to_uppercase()),
            "invalid_cursor",
        ),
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
    assert_eq!(reply.body["caught_up"], true);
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
    // A reader who follows nobody has an empty feed that is caught up. Its
    // mark is the hub's, not the reader's.
    let empty = site.feed(account(9), "").await;
    assert!(empty.post_ids().is_empty());
    assert_eq!(empty.body["caught_up"], true);
    assert_eq!(empty.body["mark"], reply.body["mark"]);
}

#[sqlx::test(migrations = false)]
async fn the_feed_follows_changes_of_the_graph_during_a_walk(pool: PgPool) {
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
    assert_eq!(first.body["caught_up"], false);
    // Unfollowing wren mid-walk drops wren's older posts.
    site.unfollow(reader, wren.account).await;
    let cursor = first.text("next_cursor").unwrap_or_default();
    let second = site.feed(reader, &format!("limit=3&cursor={cursor}")).await;
    assert_eq!(
        second.post_ids(),
        [quills[2].clone(), quills[1].clone(), quills[0].clone()]
    );
    assert_eq!(second.body["caught_up"], true);
    assert!(second.body["next_cursor"].is_null());
}

#[sqlx::test(migrations = false)]
async fn since_shows_the_new_posts_then_leads_on_to_the_old(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    let mut old = Vec::new();
    for i in 0..3 {
        old.push(publish_at(&site, &quill, &format!("Old {i}."), START + i).await);
    }
    let seen = site.feed(reader, "").await;
    assert_eq!(
        seen.post_ids(),
        [old[2].clone(), old[1].clone(), old[0].clone()]
    );
    let mark = seen.text("mark").unwrap_or_else(|| panic!("no mark"));

    // Nothing new yet: caught up at once, the same mark, and the cursor
    // starts the walk of the older posts.
    let none = site.feed(reader, &format!("since={mark}")).await;
    assert!(none.post_ids().is_empty());
    assert_eq!(none.body["caught_up"], true);
    assert_eq!(none.text("mark"), Some(mark.clone()));
    let on = none.text("next_cursor").unwrap_or_default();
    let older = site.feed(reader, &format!("cursor={on}")).await;
    assert_eq!(
        older.post_ids(),
        [old[2].clone(), old[1].clone(), old[0].clone()]
    );
    assert!(older.body["mark"].is_null());
    assert_eq!(older.body["caught_up"], true);
    assert!(older.body["next_cursor"].is_null());

    // Two new posts, read one at a time, then the older posts.
    let n1 = publish_at(&site, &quill, "New 1.", START + 10).await;
    let n2 = publish_at(&site, &quill, "New 2.", START + 11).await;
    let page = site.feed(reader, &format!("since={mark}&limit=1")).await;
    assert_eq!(page.post_ids(), std::slice::from_ref(&n2));
    assert_eq!(page.body["caught_up"], false);
    let new_mark = page.text("mark").unwrap_or_default();
    assert_ne!(new_mark, mark);
    let cursor = page.text("next_cursor").unwrap_or_default();
    // A post published during the walk is in neither walk, but in the
    // next refresh.
    let n3 = publish_at(&site, &quill, "New 3.", START + 11).await;
    let page = site.feed(reader, &format!("limit=1&cursor={cursor}")).await;
    assert_eq!(page.post_ids(), std::slice::from_ref(&n1));
    assert_eq!(page.body["caught_up"], true);
    assert!(page.body["mark"].is_null());
    let on = page.text("next_cursor").unwrap_or_default();
    let page = site.feed(reader, &format!("cursor={on}&limit=2")).await;
    assert_eq!(page.post_ids(), [old[2].clone(), old[1].clone()]);
    assert_eq!(page.body["caught_up"], false);
    let cursor = page.text("next_cursor").unwrap_or_default();
    let page = site.feed(reader, &format!("cursor={cursor}&limit=2")).await;
    assert_eq!(page.post_ids(), [old[0].clone()]);
    assert_eq!(page.body["caught_up"], true);

    // The newer mark sees only the post published during the walk.
    let page = site.feed(reader, &format!("since={new_mark}")).await;
    assert_eq!(page.post_ids(), [n3]);
    assert_eq!(page.body["caught_up"], true);
    // since goes with the first page of a walk only.
    site.feed(reader, &format!("cursor={on}&since={new_mark}"))
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
}

/// The mark of the first page of `reader`'s feed.
async fn mark_of(site: &Site, reader: AccountId) -> String {
    site.feed(reader, "")
        .await
        .text("mark")
        .unwrap_or_else(|| panic!("no mark"))
}

/// Every post of the walk of new posts since `mark`, then every post of
/// the walk of older posts its last page leads to, in pages of `limit`.
async fn refresh(
    site: &Site,
    reader: AccountId,
    mark: &str,
    limit: u32,
) -> (Vec<String>, Vec<String>) {
    let mut new = Vec::new();
    let mut query = format!("since={mark}&limit={limit}");
    loop {
        let reply = site.feed(reader, &query).await;
        new.extend(reply.post_ids());
        let next = reply.text("next_cursor").unwrap_or_default();
        query = format!("cursor={next}&limit={limit}");
        if reply.body["caught_up"] == true {
            break;
        }
    }
    let mut older = Vec::new();
    loop {
        let reply = site.feed(reader, &query).await;
        older.extend(reply.post_ids());
        match reply.text("next_cursor") {
            Some(next) => query = format!("cursor={next}&limit={limit}"),
            None => return (new, older),
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_post_of_the_same_second_with_a_smaller_id_is_new(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    let first = publish_at(&site, &quill, "First.", START).await;
    let mark = mark_of(&site, reader).await;

    // A post in the same second whose id sorts below the first's, so it
    // lands below the first post in the display order.
    let smaller = (0..64)
        .map(|i| quill.post_at(&[&format!("Same second {i}.")], START))
        .find(|envelope| post_id(envelope) < first)
        .unwrap_or_else(|| panic!("no smaller post id"));
    site.publish(&quill, &smaller)
        .await
        .assert_status(StatusCode::CREATED);
    for limit in [1, 20] {
        let (new, older) = refresh(&site, reader, &mark, limit).await;
        assert_eq!(new, [post_id(&smaller)], "{limit}");
        assert_eq!(older, std::slice::from_ref(&first), "{limit}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_follow_between_two_refreshes_brings_old_posts_into_the_older_walk(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    let q1 = publish_at(&site, &quill, "Quill one.", START).await;
    let w1 = publish_at(&site, &wren, "Wren one.", START + 1).await;
    let mark = mark_of(&site, reader).await;

    // Wren's post came before the mark, so it is not new, and it shows in
    // the older walk at its place.
    site.follow(reader, wren.account).await;
    let (new, older) = refresh(&site, reader, &mark, 1).await;
    assert!(new.is_empty());
    assert_eq!(older, [w1.clone(), q1.clone()]);
    // A post of wren after the mark is new.
    let w2 = publish_at(&site, &wren, "Wren two.", START + 2).await;
    let (new, older) = refresh(&site, reader, &mark, 1).await;
    assert_eq!(new, [w2]);
    assert_eq!(older, [w1, q1]);
}

#[sqlx::test(migrations = false)]
async fn a_deletion_between_two_refreshes_leaves_both_walks(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    let q1 = publish_at(&site, &quill, "One.", START).await;
    let q2 = publish_at(&site, &quill, "Two.", START + 1).await;
    let mark = mark_of(&site, reader).await;
    let q3 = publish_at(&site, &quill, "Three.", START + 2).await;
    let q4 = publish_at(&site, &quill, "Four.", START + 3).await;
    for id in [&q1, &q3] {
        site.delete(quill.account, id)
            .await
            .assert_status(StatusCode::NO_CONTENT);
    }
    for limit in [1, 20] {
        let (new, older) = refresh(&site, reader, &mark, limit).await;
        assert_eq!(new, std::slice::from_ref(&q4), "{limit}");
        assert_eq!(older, std::slice::from_ref(&q2), "{limit}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_forged_cursor_at_the_edges_leads_only_to_cursors_the_hub_accepts(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    for i in 0..3 {
        publish_at(&site, &quill, &format!("Post {i}."), START + i).await;
    }
    let largest = format!("{:016x}", i64::MAX);
    let top_id = format!("01{}", "ff".repeat(32));
    // A mark with the largest number, and feed cursors with the largest
    // bounds and the largest place, with and without a lower bound.
    let starts = [
        format!("since=03{largest}"),
        format!("cursor=0203{largest}{largest}{largest}{top_id}"),
        format!("cursor=0202{largest}{}{largest}{top_id}", "0".repeat(16)),
        format!("cursor=0201{largest}{largest}{}", "0".repeat(82)),
        format!("cursor=0200{largest}{}", "0".repeat(98)),
    ];
    for start in starts {
        for limit in [1, 50] {
            // Follow every cursor the answers give, to the end.
            let mut query = format!("{start}&limit={limit}");
            for _ in 0..10 {
                let reply = site.feed(reader, &query).await;
                reply.assert_status(StatusCode::OK);
                if let Some(mark) = reply.text("mark") {
                    site.feed(reader, &format!("since={mark}"))
                        .await
                        .assert_status(StatusCode::OK);
                }
                match reply.text("next_cursor") {
                    Some(next) => query = format!("cursor={next}&limit={limit}"),
                    None => break,
                }
            }
        }
    }
    // A creator's cursor at the largest place.
    let reply = site
        .account_page(
            quill.account,
            &format!("cursor=01{largest}{top_id}&limit=1"),
        )
        .await;
    let next = reply.text("next_cursor").unwrap_or_default();
    site.account_page(quill.account, &format!("cursor={next}"))
        .await
        .assert_status(StatusCode::OK);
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
    let account_cursor = site
        .account_page(quill.account, "limit=1")
        .await
        .text("next_cursor")
        .unwrap_or_default();

    for (query, code) in [
        (format!("cursor={mark}"), "invalid_cursor"),
        (format!("cursor={account_cursor}"), "invalid_cursor"),
        (format!("since={cursor}"), "invalid_cursor"),
        ("limit=0".to_owned(), "invalid_limit"),
        ("other=1".to_owned(), "malformed"),
        (format!("cursor={cursor}&cursor={cursor}"), "malformed"),
    ] {
        site.feed(reader, &query)
            .await
            .assert_refused(StatusCode::BAD_REQUEST, code);
    }
    site.call("GET", "/posts/feed", None)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}

/// Every page of a walk, as the bodies the routes answered: a creator's
/// posts without a signature if `reader` is `None`, else the feed of
/// `reader`.
async fn walk_bodies(
    site: &Site,
    account: AccountId,
    reader: Option<AccountId>,
    limit: u32,
) -> Vec<serde_json::Value> {
    let mut bodies = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut query = format!("limit={limit}");
        if let Some(cursor) = &cursor {
            query.push_str(&format!("&cursor={cursor}"));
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
    // Four creators with six posts each, two seconds apart, and one more
    // post signed by a second key, at a place of its own in each list,
    // newest first: the first, the third, the fourth (right after a page
    // of three) and the last.
    let places: [(u8, u64); 4] = [(1, 13), (2, 9), (3, 7), (4, 1)];
    let mut withheld = Vec::new();
    let mut lists = Vec::new();
    for (seed, offset) in places {
        let base = START + 100 * u64::from(seed);
        let creator = site.creator(account(seed), seed).await;
        for j in 0..6 {
            publish_at(&site, &creator, &format!("Post {j}."), base + 2 + 2 * j).await;
        }
        let second = Creator {
            account: creator.account,
            key: device_key(seed + 50),
        };
        site.add_key(second.account, second.key.verifying_key())
            .await;
        let id = publish_at(&site, &second, "Withheld.", base + offset).await;
        let reader = account(seed + 20);
        site.follow(reader, creator.account).await;
        site.follow(everyone, creator.account).await;
        withheld.push((second, id, base + offset));
        lists.push((creator.account, reader));
    }
    // While its key stands, each post is served.
    for ((creator, _), (_, id, _)) in lists.iter().zip(&withheld) {
        assert!(site.walk_account(*creator, 50).await.contains(id));
    }

    async fn answers(
        site: &Site,
        lists: &[(AccountId, AccountId)],
        everyone: AccountId,
    ) -> Vec<Vec<serde_json::Value>> {
        let mut out = Vec::new();
        for limit in [1, 2, 3, 6, 7, 50] {
            for (creator, reader) in lists {
                out.push(walk_bodies(site, *creator, None, limit).await);
                out.push(walk_bodies(site, *creator, Some(*reader), limit).await);
            }
            out.push(walk_bodies(site, everyone, Some(everyone), limit).await);
        }
        out
    }

    // Revoked at its receipt time, each such post is withheld.
    for (second, _, at) in &withheld {
        site.revoke_at(second.key_id(), *at).await;
    }
    let with = answers(&site, &lists, everyone).await;
    for page in with.iter().flatten() {
        for (_, id, _) in &withheld {
            assert!(!page.to_string().contains(id.as_str()), "{page:#}");
        }
    }
    // Deleted instead, the answers are the same, byte for byte.
    for (second, id, _) in &withheld {
        site.delete(second.account, id)
            .await
            .assert_status(StatusCode::NO_CONTENT);
    }
    let without = answers(&site, &lists, everyone).await;
    assert_eq!(with.len(), without.len());
    for (a, b) in with.iter().zip(&without) {
        assert_eq!(a, b);
    }
}
