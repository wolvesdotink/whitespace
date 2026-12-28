//! The question to a list of known pictures. The list is a double in memory,
//! and the pictures are bytes that a test scanner accepts.

use crate::common;

use std::sync::Arc;

use axum::http::StatusCode;
use sqlx::PgPool;
use ws_core::TestList;
use ws_media::{GrantKey, HostedMedia, Limits, ask_about_waiting_pictures, withheld};
use ws_protocol::ContentId;

use common::*;

/// A hub on `pool` that asks `list`, with `storage` as its provider.
async fn hub(pool: &PgPool, storage: &Arc<FakeStorage>, list: Option<&Arc<TestList>>) -> Site {
    let key = GrantKey::from_seed(&GRANT_SEED);
    let limits = Limits {
        lease_term_secs: TERM,
        ..Limits::default()
    };
    let hosted = HostedMedia::new(storage.clone(), key, BASE_URL, limits).unwrap();
    let mut hosted = passing(hosted);
    if let Some(list) = list {
        hosted = hosted.with_known_images(list.clone());
    }
    Site::build_with(pool.clone(), |media| media, Some(hosted), storage.clone()).await
}

/// The last fingerprint of `picture`, which a match does not need to be alone.
fn fingerprint(picture: &[u8]) -> [u8; 32] {
    test_shown(picture).fingerprints[3]
}

/// Publishes a picture's manifest, which no answer of a list may refuse.
async fn register(site: &Site, creator: &Creator, picture: &[u8], created_at: u64) {
    site.storage.put(picture);
    let manifest = creator.manifest_with(&[Item::of(picture)], created_at, None);
    let reply = site.register(creator, &manifest).await;
    reply.assert_status(StatusCode::CREATED);
}

/// What the hub keeps of a picture: the state, the category, and whether it
/// still has the fingerprint.
async fn kept(site: &Site, picture: &[u8]) -> Option<(String, Option<String>, bool)> {
    let sql = "SELECT state, category, fingerprints IS NOT NULL FROM media.known_images
               WHERE content_id = $1";
    let row = sqlx::query_as(sql).bind(ContentId::of(picture).to_bytes().to_vec());
    row.fetch_optional(&site.pool).await.unwrap()
}

async fn is_withheld(site: &Site, picture: &[u8]) -> bool {
    let mut conn = site.pool.acquire().await.unwrap();
    withheld(&mut conn, ContentId::of(picture)).await.unwrap()
}

#[sqlx::test(migrations = false)]
async fn a_picture_on_the_list_is_accepted_and_withheld(pool: PgPool) {
    let (list, storage) = (Arc::new(TestList::default()), Arc::new(FakeStorage::new()));
    let site = hub(&pool, &storage, Some(&list)).await;
    let quill = site.creator(account(1), 1).await;
    let (known, other) = (object(1, 100), object(2, 100));
    list.add(fingerprint(&known));
    register(&site, &quill, &known, START).await;
    register(&site, &quill, &other, START).await;
    let matched = Some(("match".to_owned(), Some("test".to_owned()), false));
    assert_eq!(kept(&site, &known).await, matched);
    assert!(is_withheld(&site, &known).await);
    assert_eq!(
        kept(&site, &other).await,
        Some(("clear".to_owned(), None, false))
    );
    assert!(!is_withheld(&site, &other).await);

    // What the hub made of it is withheld too.
    let made = object(3, 100);
    let derived = sqlx::query("INSERT INTO media.derived_objects VALUES ($1, $2)");
    let derived = derived.bind(ContentId::of(&known).to_bytes().to_vec());
    let derived = derived.bind(ContentId::of(&made).to_bytes().to_vec());
    derived.execute(&site.pool).await.unwrap();
    assert!(is_withheld(&site, &made).await);
}

/// A known picture takes what it stands beside with it, such as the video whose
/// poster it is, but not from a manifest that does not show it. A refuted match
/// takes nothing.
#[sqlx::test(migrations = false)]
async fn what_stands_beside_a_known_picture_is_withheld_with_it(pool: PgPool) {
    let (list, storage) = (Arc::new(TestList::default()), Arc::new(FakeStorage::new()));
    let site = hub(&pool, &storage, Some(&list)).await;
    let quill = site.creator(account(1), 1).await;
    let other = site.creator(account(2), 2).await;
    let (poster, video, piece) = (object(1, 100), object(2, 100), object(3, 100));
    list.add(fingerprint(&poster));
    let derived = sqlx::query("INSERT INTO media.derived_objects VALUES ($1, $2)");
    let derived = derived.bind(ContentId::of(&video).to_bytes().to_vec());
    let derived = derived.bind(ContentId::of(&piece).to_bytes().to_vec());
    derived.execute(&site.pool).await.unwrap();
    let register = async |creator: &Creator, objects: &[&[u8]]| {
        for bytes in objects {
            site.storage.put(bytes);
        }
        let manifest = creator.manifest(objects);
        let reply = site.register(creator, &manifest).await;
        reply.assert_status(StatusCode::CREATED);
        manifest_id(&manifest)
    };
    let withheld = async || {
        let video = is_withheld(&site, &video).await;
        assert_eq!(is_withheld(&site, &piece).await, video);
        video
    };
    let known = register(&quill, &[&poster, &video]).await;
    assert!(withheld().await);
    let clean = register(&other, &[&video]).await;
    assert!(!withheld().await);
    for (creator, manifest) in [(&other, &clean), (&quill, &known)] {
        let deleted = site.delete(creator.account, manifest).await;
        deleted.assert_status(StatusCode::NO_CONTENT);
        assert!(withheld().await);
    }
    let refuted = "UPDATE media.known_images SET state = 'refuted' WHERE state = 'match'";
    sqlx::query(refuted).execute(&site.pool).await.unwrap();
    assert!(!withheld().await);
}

/// While the list is away no picture waits for it, and once it answers the hub
/// asks about each that waited and forgets its fingerprint.
#[sqlx::test(migrations = false)]
async fn a_picture_without_an_answer_is_asked_about_later(pool: PgPool) {
    let (list, storage) = (Arc::new(TestList::default()), Arc::new(FakeStorage::new()));
    let site = hub(&pool, &storage, Some(&list)).await;
    let quill = site.creator(account(1), 1).await;
    let (known, other) = (object(1, 100), object(2, 100));
    list.add(fingerprint(&known));
    list.set_away(true);
    for picture in [&known, &other] {
        register(&site, &quill, picture, START).await;
        assert_eq!(
            kept(&site, picture).await,
            Some(("waiting".to_owned(), None, true))
        );
        assert!(!is_withheld(&site, picture).await);
    }
    assert_eq!(list.asked(), 1, "the second upload did not wait");
    ask_about_waiting_pictures(&site.state).await.unwrap();
    assert_eq!(list.asked(), 2, "the pass ended without an answer");

    list.set_away(false);
    ask_about_waiting_pictures(&site.state).await.unwrap();
    assert!(is_withheld(&site, &known).await);
    assert_eq!(
        kept(&site, &other).await,
        Some(("clear".to_owned(), None, false))
    );
    register(&site, &quill, &object(3, 100), START).await;
    assert_eq!(list.asked(), 5, "uploads ask again");
}

/// A picture for which the list fails every time holds up neither the others
/// that wait nor new uploads.
#[sqlx::test(migrations = false)]
async fn a_list_that_fails_for_one_picture_answers_for_the_others(pool: PgPool) {
    let (list, storage) = (Arc::new(TestList::default()), Arc::new(FakeStorage::new()));
    let site = hub(&pool, &storage, Some(&list)).await;
    let quill = site.creator(account(1), 1).await;
    let (failing, known, new) = (object(1, 100), object(2, 100), object(3, 100));
    list.add(fingerprint(&known));
    list.fail_for(fingerprint(&failing));
    list.set_away(true);
    register(&site, &quill, &failing, START).await;
    register(&site, &quill, &known, START).await;
    ask_about_waiting_pictures(&site.state).await.unwrap();

    // It is the one asked about longest ago, so it ends the first pass.
    list.set_away(false);
    ask_about_waiting_pictures(&site.state).await.unwrap();
    assert!(!is_withheld(&site, &known).await);
    ask_about_waiting_pictures(&site.state).await.unwrap();
    assert!(is_withheld(&site, &known).await);
    register(&site, &quill, &new, START).await;
    assert_eq!(
        kept(&site, &new).await,
        Some(("clear".to_owned(), None, false))
    );
}

/// Without a list the hub keeps nothing. With one it asks about a picture it
/// had accepted before once somebody publishes it again, and what a person said
/// of a match stays.
#[sqlx::test(migrations = false)]
async fn a_list_is_asked_from_when_the_hub_has_one(pool: PgPool) {
    let (list, storage) = (Arc::new(TestList::default()), Arc::new(FakeStorage::new()));
    let picture = object(1, 100);
    list.add(fingerprint(&picture));
    let before = hub(&pool, &storage, None).await;
    let quill = before.creator(account(1), 1).await;
    register(&before, &quill, &picture, START).await;
    assert_eq!(kept(&before, &picture).await, None);

    let site = hub(&pool, &storage, Some(&list)).await;
    register(&site, &quill, &picture, START - 1).await;
    assert!(is_withheld(&site, &picture).await);

    let refuted = "UPDATE media.known_images SET state = 'refuted'";
    sqlx::query(refuted).execute(&site.pool).await.unwrap();
    sqlx::query("DELETE FROM media.scanned_objects")
        .execute(&site.pool)
        .await
        .unwrap();
    register(&site, &quill, &picture, START - 2).await;
    assert_eq!(list.asked(), 2);
    assert!(!is_withheld(&site, &picture).await);
}
