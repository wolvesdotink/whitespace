//! The directory answers next to served posts, and the signing window of
//! the hub media key.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::Value;
use sqlx::PgPool;
use ws_posts::HubMediaKey;
use ws_protocol::{KeyId, UnixTime};

fn strings(value: &Value) -> Vec<Vec<u8>> {
    value
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {value}"))
        .iter()
        .map(|v| unb64(v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))))
        .collect()
}

fn media_id() -> KeyId {
    HubMediaKey::from_seed(&MEDIA_SEED).key_id()
}

#[sqlx::test(migrations = false)]
async fn a_read_carries_the_answers_for_its_signer_and_media_key(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("With its answers.");
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    // Publishing asks the directory nothing.
    assert!(site.hub.take_calls().is_empty());

    let read = site.read(&post_id(&envelope)).await;
    let body = read.assert_status(StatusCode::OK);
    assert_eq!(
        strings(&body["directory"]["key_standings"]),
        vec![TestHubDirectory::standing(&quill.key_id())]
    );
    assert_eq!(
        strings(&body["directory"]["hub_key_certificates"]),
        vec![TestHubDirectory::certificate(&media_id())]
    );
    assert_eq!(
        site.hub.take_calls(),
        vec![(vec![quill.key_id()], vec![media_id()])]
    );
}

#[sqlx::test(migrations = false)]
async fn a_page_asks_the_directory_once_for_each_key(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    // Two device keys of one account and one of another, six posts.
    let quill2 = site.creator(account(1), 3).await;
    for (i, creator) in [&quill, &wren, &quill2, &quill, &wren, &quill2]
        .into_iter()
        .enumerate()
    {
        let envelope = creator.post(&format!("Post {i}."));
        site.publish(creator, &envelope)
            .await
            .assert_status(StatusCode::CREATED);
    }
    let mut keys = vec![quill.key_id(), quill2.key_id(), wren.key_id()];
    keys.sort_unstable();

    let page = site.account_page(account(1), "").await;
    let body = page.assert_status(StatusCode::OK);
    assert_eq!(page.post_ids().len(), 4);
    let mut quill_keys = vec![quill.key_id(), quill2.key_id()];
    quill_keys.sort_unstable();
    assert_eq!(
        strings(&body["directory"]["key_standings"]),
        quill_keys
            .iter()
            .map(TestHubDirectory::standing)
            .collect::<Vec<_>>()
    );
    assert_eq!(site.hub.take_calls(), vec![(quill_keys, vec![media_id()])]);

    let reader = account(9);
    site.follow(reader, account(1)).await;
    site.follow(reader, account(2)).await;
    let feed = site.feed(reader, "limit=50").await;
    let body = feed.assert_status(StatusCode::OK);
    assert_eq!(feed.post_ids().len(), 6);
    assert_eq!(strings(&body["directory"]["key_standings"]).len(), 3);
    assert_eq!(
        strings(&body["directory"]["hub_key_certificates"]),
        vec![TestHubDirectory::certificate(&media_id())]
    );
    assert_eq!(site.hub.take_calls(), vec![(keys, vec![media_id()])]);

    // An empty page asks nothing and carries empty lists.
    let empty = site.account_page(account(5), "").await;
    let body = empty.assert_status(StatusCode::OK);
    assert!(strings(&body["directory"]["key_standings"]).is_empty());
    assert!(strings(&body["directory"]["hub_key_certificates"]).is_empty());
    assert!(site.hub.take_calls().is_empty());
}

#[sqlx::test(migrations = false)]
async fn a_page_names_every_media_key_that_signed_one_of_its_records(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    let old = quill.post("First key.");
    site.publish(&quill, &old)
        .await
        .assert_status(StatusCode::CREATED);
    let second = HubMediaKey::from_seed(&[0x77; 32]);
    let rotated = Site::build(pool, |posts| posts, Some(second.clone())).await;
    let new = quill.post("Second key.");
    rotated
        .publish(&quill, &new)
        .await
        .assert_status(StatusCode::CREATED);
    let page = rotated.account_page(account(1), "").await;
    page.assert_status(StatusCode::OK);
    let mut media = vec![media_id(), second.key_id()];
    media.sort_unstable();
    assert_eq!(
        rotated.hub.take_calls(),
        vec![(vec![quill.key_id()], media)]
    );
}

/// A site whose media key may sign from `from` up to `until`.
async fn windowed(pool: PgPool, from: u64, until: u64) -> Site {
    let key = HubMediaKey::from_seed(&MEDIA_SEED)
        .with_signing_window(UnixTime::from_secs(from), UnixTime::from_secs(until));
    Site::build(pool, |posts| posts, Some(key)).await
}

#[sqlx::test(migrations = false)]
async fn the_media_key_signs_up_to_the_last_second_of_its_window(pool: PgPool) {
    let until = START + 100;
    let site = windowed(pool, START, until).await;
    let quill = site.creator(account(1), 1).await;

    site.set_clock(until - 1).await;
    let last = quill.post_at(&["The last second."], until - 1);
    let reply = site.publish(&quill, &last).await;
    reply.assert_status(StatusCode::CREATED);
    assert_eq!(signed_time(&reply.record()), until - 1);

    site.set_clock(until).await;
    let late = quill.post_at(&["One second late."], until);
    site.publish(&quill, &late)
        .await
        .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "hub_key_unusable");
    // Nothing of the refused publication is stored.
    assert_eq!(site.rows().await, 1);
    assert_eq!(site.events("posts.post_published").await, 1);
    site.read(&post_id(&late))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");

    site.set_clock(until + 1).await;
    let later = quill.post_at(&["Two seconds late."], until + 1);
    site.publish(&quill, &later)
        .await
        .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "hub_key_unusable");
    // A retry of a post published inside the window still gets its record:
    // it signs nothing new.
    site.publish(&quill, &last)
        .await
        .assert_status(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn the_media_key_signs_from_the_first_second_of_its_window(pool: PgPool) {
    let from = START + 10;
    let site = windowed(pool, from, START + 1000).await;
    let quill = site.creator(account(1), 1).await;

    site.set_clock(from - 1).await;
    let early = quill.post_at(&["One second early."], from - 1);
    site.publish(&quill, &early)
        .await
        .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "hub_key_unusable");
    site.set_clock(from).await;
    site.publish(&quill, &early)
        .await
        .assert_status(StatusCode::CREATED);
    site.set_clock(from + 1).await;
    let next = quill.post_at(&["Inside."], from + 1);
    site.publish(&quill, &next)
        .await
        .assert_status(StatusCode::CREATED);
}
