//! Highlights: where one shows, and how many there can be.

use crate::common;

use axum::http::StatusCode;
use common::*;
use serde_json::json;
use sqlx::PgPool;
use ws_posts::MAX_HIGHLIGHTS;
use ws_posts::ordering::EXPLORE_PERIOD_SECS;

/// Publishes a post of `creator` with `text` as a highlight.
async fn highlight(site: &Site, creator: &Creator, text: &str) -> (String, Reply) {
    let envelope = creator.post(text);
    let id = post_id(&envelope);
    let body = json!({ "post": b64(&envelope), "highlight": true }).to_string();
    let reply = site.put_raw(creator.account, &id, body.into_bytes()).await;
    (id, reply)
}

async fn highlights(site: &Site, creator: &Creator) -> Reply {
    let path = format!("/posts/highlights/{}", id(creator.account));
    site.call("GET", &path, None).await
}

#[sqlx::test(migrations = false)]
async fn a_highlight_stands_in_its_row_and_a_link_and_the_search_find_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let fern = site.creator(account(1), 1).await;
    let reader = account(2);
    site.follow(reader, fern.account).await;
    let post = fern.post("Moss on the roof.");
    site.publish(&fern, &post)
        .await
        .assert_status(StatusCode::CREATED);
    let mut kept = Vec::new();
    // As many as explore takes of one author, all newer than the post.
    for text in ["Moss at dawn.", "Moss at noon.", "Moss at dusk."] {
        let (id, reply) = highlight(&site, &fern, text).await;
        reply.assert_status(StatusCode::CREATED);
        kept.insert(0, id);
    }

    let row = highlights(&site, &fern).await;
    assert_eq!(row.post_ids(), kept);
    assert_eq!(row.body["next_cursor"], json!(null));
    let post = vec![post_id(&post)];
    assert_eq!(site.account_page(fern.account, "").await.post_ids(), post);
    assert_eq!(site.feed(reader, "").await.post_ids(), post);
    site.set_clock(START + EXPLORE_PERIOD_SECS).await;
    let explore = site.call("GET", "/posts/explore", None).await;
    assert_eq!(explore.post_ids(), post);

    // Whoever comes by a link or the search learns why no list has it.
    let found = site.call("GET", "/posts/search?q=dusk", None).await;
    assert_eq!(found.post_ids(), kept[..1]);
    assert_eq!(found.body["posts"][0]["highlight"], true);
    assert_eq!(site.read(&kept[0]).await.body["highlight"], true);
    assert!(site.read(&post[0]).await.body.get("highlight").is_none());
    let export = site.export(fern.account).await;
    assert_eq!(export[2]["data"]["places"]["highlight"], true);
}

#[sqlx::test(migrations = false)]
async fn a_person_has_at_most_so_many_highlights_and_a_removed_one_counts(pool: PgPool) {
    let site = Site::start(pool).await;
    let fern = site.creator(account(1), 1).await;
    let mut ids = Vec::new();
    for number in 0..MAX_HIGHLIGHTS {
        let (id, reply) = highlight(&site, &fern, &format!("Leaf {number}")).await;
        reply.assert_status(StatusCode::CREATED);
        ids.push(id);
    }
    sqlx::query("UPDATE posts.posts SET withheld_by = $1 WHERE seq = 1")
        .bind(&[7_u8; 16][..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let (_, full) = highlight(&site, &fern, "One more leaf").await;
    full.assert_refused(StatusCode::CONFLICT, "too_many_highlights");
    // An ordinary post is not counted, and another person has room.
    let post = fern.post("A post");
    let post = site.publish(&fern, &post).await;
    post.assert_status(StatusCode::CREATED);
    let moss = site.creator(account(2), 2).await;
    let (_, other) = highlight(&site, &moss, "A leaf").await;
    other.assert_status(StatusCode::CREATED);

    // Its author deletes the removed one, which stays for the case.
    let gone = site.delete(fern.account, &ids[0]).await;
    gone.assert_status(StatusCode::NO_CONTENT);
    let (_, fits) = highlight(&site, &fern, "One more leaf").await;
    fits.assert_status(StatusCode::CREATED);
    let gone = site.delete(fern.account, &ids[1]).await;
    gone.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(highlights(&site, &fern).await.post_ids().len(), 49);

    // One that was removed without a word leaves room as a deleted one does.
    // If it comes back, the row shows one more than anybody can publish.
    let withheld = async |case: Option<[u8; 16]>| {
        sqlx::query("UPDATE posts.posts SET withheld_by = $1 WHERE seq = 3")
            .bind(case.map(|case| case.to_vec()))
            .execute(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    };
    withheld(Some(UNTOLD)).await;
    for text in ["At dawn.", "At dusk."] {
        let (_, fits) = highlight(&site, &fern, text).await;
        fits.assert_status(StatusCode::CREATED);
    }
    let (_, full) = highlight(&site, &fern, "At noon.").await;
    full.assert_refused(StatusCode::CONFLICT, "too_many_highlights");
    withheld(None).await;
    assert_eq!(highlights(&site, &fern).await.post_ids().len(), 51);
}
