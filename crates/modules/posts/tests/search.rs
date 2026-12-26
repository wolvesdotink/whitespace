//! The search for posts: which words find which post, the two orders and
//! what a search leaves out.

use crate::common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use ws_core::AppState;

/// Publishes a post of `creator` with `texts` as its text blocks, with the
/// clock moved to `at`, and returns its id.
async fn publish_at(site: &Site, creator: &Creator, texts: &[&str], at: u64) -> String {
    site.set_clock(at).await;
    let envelope = creator.post_at(texts, at);
    let published = site.publish(creator, &envelope).await;
    published.assert_status(StatusCode::CREATED);
    post_id(&envelope)
}

async fn search(site: &Site, query: &str) -> Reply {
    let path = format!("/posts/search?{query}");
    site.call("GET", &path, None).await
}

async fn run(site: &Site, sql: &'static str) {
    let done = sqlx::query(sql).execute(&site.pool).await;
    done.unwrap_or_else(|err| panic!("{err}: {sql}"));
}

#[sqlx::test(migrations = false)]
async fn a_post_is_found_by_its_words_and_their_forms_in_german_and_english(pool: PgPool) {
    let site = Site::start(pool).await;
    let fern = site.creator(account(1), 1).await;
    let mut ids = Vec::new();
    for (texts, at) in [
        (&["Neue Häuser am See.", "Moss.North"][..], START),
        (&["Die Haustür, <frisch> gestrichen"], START + 1),
        (&["Two photos of a running dog"], START + 2),
    ] {
        ids.push(publish_at(&site, &fern, texts, at).await);
    }
    let long = format!("q=dog%20{}", "x".repeat(200));
    for (query, found) in [
        // The start of a word, or another form of it.
        ("Haus", vec![1, 0]),
        ("H%C3%A4user", vec![0]),
        ("t%C3%BCr", vec![]),
        ("Foto", vec![]),
        ("photo", vec![2]),
        ("run%20dogs", vec![2]),
        // Every word, of any text block, whatever marks stand between them.
        ("see%20north", vec![0]),
        ("see%20dog", vec![]),
        ("frisch", vec![1]),
        // A letter alone is a word and not the start of one, and a word that
        // no stemmer keeps still counts.
        ("d", vec![]),
        ("a", vec![2]),
        ("die", vec![1]),
        // Any text is a search. The ninth word does not count.
        (
            "a%20of%20dog%20two%20run%20runs%20photos%20photo%20see",
            vec![2],
        ),
        ("%00%5C'%26!(", vec![]),
        ("", vec![]),
    ] {
        let reply = search(&site, &format!("q={query}")).await;
        let expected: Vec<_> = found.iter().map(|&n: &usize| ids[n].clone()).collect();
        assert_eq!(reply.post_ids(), expected, "{query}");
    }
    assert!(search(&site, &long).await.post_ids().is_empty());

    // Not once it is removed, again once it is back, never once it is deleted.
    let removed = "UPDATE posts.posts SET withheld_by = substr(post_id, 2, 16)";
    run(&site, removed).await;
    assert!(search(&site, "q=dog").await.post_ids().is_empty());
    run(&site, "UPDATE posts.posts SET withheld_by = NULL").await;
    assert_eq!(search(&site, "q=dog").await.post_ids(), ids[2..]);
    let deleted = site.delete(fern.account, &ids[2]).await;
    deleted.assert_status(StatusCode::NO_CONTENT);
    assert!(search(&site, "q=dog").await.post_ids().is_empty());

    // One that the hub published before it had a search, after a round.
    run(&site, "UPDATE posts.posts SET words = NULL").await;
    assert!(search(&site, "q=haus").await.post_ids().is_empty());
    let state = AppState::new(site.pool.clone());
    assert_eq!(ws_posts::index_posts(&state).await, Ok(()));
    let found = search(&site, "q=haus").await;
    assert_eq!(found.post_ids(), [ids[1].clone(), ids[0].clone()]);
}

#[sqlx::test(migrations = false)]
async fn a_search_reads_on_in_the_order_it_names(pool: PgPool) {
    let site = Site::start(pool).await;
    let fern = site.creator(account(1), 1).await;
    let mut ids = Vec::new();
    // Two of one second.
    for (text, at) in [("Moss 1", 0), ("Moss 2", 1), ("Moss 3", 1), ("Moss 4", 2)] {
        ids.push(publish_at(&site, &fern, &[text], START + at).await);
    }
    for (sort, other, rule) in [
        ("oldest", "newest", "oldest_first"),
        ("newest", "oldest", "newest_first"),
    ] {
        let mut read = Vec::new();
        let mut next = String::new();
        loop {
            let query = format!("q=moss&sort={sort}&limit=3{next}");
            let page = search(&site, &query).await;
            read.extend(page.post_ids());
            assert_eq!(page.body["rule"], rule);
            let Some(cursor) = page.text("next_cursor") else {
                break;
            };
            let refused = search(&site, &format!("q=moss&sort={other}&cursor={cursor}")).await;
            refused.assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor");
            next = format!("&cursor={cursor}");
        }
        assert_eq!(read, ids, "{sort}");
        ids.reverse();
    }
    let newest = search(&site, "q=moss").await;
    ids.reverse();
    assert_eq!(newest.post_ids(), ids);
    for query in [
        "limit=1",
        "q=%FF",
        "q=moss&sort=likes",
        "q=moss&order=newest",
    ] {
        let refused = search(&site, query).await;
        refused.assert_refused(StatusCode::BAD_REQUEST, "malformed");
    }
}

/// The posts of a key that the hub does not know stand for all that a reader
/// does not find.
#[sqlx::test(migrations = false)]
async fn a_search_goes_past_a_thousand_other_posts_and_ends_after_a_thousand_hidden_ones(
    pool: PgPool,
) {
    let site = Site::start(pool).await;
    let fern = site.creator(account(1), 1).await;
    let old = publish_at(&site, &fern, &["Moss and ferns"], START).await;
    run(
        &site,
        "INSERT INTO posts.posts (post_id, account, received_at, published_at, seq, envelope,
                                  signer_key_id, record, media_key_id, words)
         SELECT '\\x01' || sha256(n::text::bytea), account, received_at, published_at, seq + n,
                envelope, sha256('nobody'), record, media_key_id, 'moss'
         FROM posts.posts, generate_series(1, 1000) AS n",
    )
    .await;
    assert_eq!(
        search(&site, "q=fern").await.post_ids(),
        std::slice::from_ref(&old)
    );
    let hidden = search(&site, "q=moss").await;
    assert!(hidden.post_ids().is_empty());
    assert_eq!(hidden.text("next_cursor"), None);
    let oldest = search(&site, "q=moss&sort=oldest").await;
    assert_eq!(oldest.post_ids(), [old]);
}
