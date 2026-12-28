//! The relay of photos in the complete application, from a node that is a
//! stand-in. `readers.rs` and `organisation_accounts.rs` ask who gets one.

use crate::common;

use std::sync::Arc;

use axum::http::StatusCode;
use common::devices::{Device, Setup, hex};
use common::images::png;
use common::relay::{Answer, PhotoNode, give_preview, move_photos, path, preview_path, relay_from};
use common::storage::{photo_post, start_hosted};
use common::{Reply, get};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::ContentId;

async fn relayed(setup: &Setup, post: &str, photo: &[u8]) -> Reply {
    setup.send(get(&path(post, photo))).await
}

async fn run(pool: &PgPool, sql: &'static str) {
    let done = sqlx::query(sql).execute(pool).await;
    done.unwrap_or_else(|err| panic!("{err}: {sql}"));
}

/// The bytes count for the author, together with those of others and without
/// the photo.
#[sqlx::test(migrations = false)]
async fn a_photo_on_a_node_comes_through_the_hub_and_counts_for_its_author(pool: PgPool) {
    let (mut setup, hosted, _dir) = start_hosted(&pool, None).await;
    let node = Arc::new(PhotoNode::default());
    relay_from(&mut setup, &hosted, node.clone());
    let (author, other) = (setup.device().await, setup.device().await);
    let photos = [png(12_600, 1), png(12_500, 2)];
    let mut posts = Vec::new();
    for (device, photo) in [&author, &other].into_iter().zip(&photos) {
        posts.push(photo_post(&setup, device, photo).await);
        node.hold(photo);
    }
    move_photos(&pool).await;
    for (post, photo) in [(0, 0), (0, 0), (1, 1)] {
        let reply = relayed(&setup, &posts[post], &photos[photo]).await;
        assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
        assert_eq!(reply.body, photos[photo]);
        for (header, value) in [
            ("content-type", "image/png"),
            ("content-length", &photos[photo].len().to_string()),
            ("x-content-type-options", "nosniff"),
            // A copy on the way would outlast a removal.
            ("cache-control", "no-store"),
        ] {
            assert_eq!(reply.header(header), value);
        }
    }

    run(&pool, "DELETE FROM ws_core.events").await;
    for _ in 0..2 {
        let written = ws_media::write_relayed(&setup.state).await;
        written.unwrap_or_else(|err| panic!("{err}"));
    }
    let events = sqlx::query_scalar("SELECT payload FROM ws_core.events");
    let events: Vec<Value> = events.fetch_all(&pool).await.unwrap();
    let [event] = &events[..] else {
        panic!("{events:?}");
    };
    let day = event["platform"][0]["day"].clone();
    let served = |amount: &str| json!({"day": day, "kind": "served_bytes", "amount": amount});
    let of = |device: &Device, amount| {
        let mut entry = served(amount);
        entry["account"] = json!(hex(device.account.as_bytes()));
        entry
    };
    let mut entries = [of(&author, "25200"), of(&other, "12500")];
    entries.sort_by_key(|entry| entry["account"].to_string());
    let expected = json!({"source": "media_relay", "entries": entries,
                          "platform": [served("37700")]});
    assert_eq!(event, &expected);
}

/// One answer for all of it, and the node is not asked. So the relay fetches
/// nothing but the photos of what the hub publishes.
#[sqlx::test(migrations = false)]
async fn what_the_relay_does_not_serve_looks_like_nothing(pool: PgPool) {
    let (mut setup, hosted, _dir) = start_hosted(&pool, None).await;
    let node = Arc::new(PhotoNode::default());
    let author = setup.device().await;
    let photos = [png(12_600, 1), png(12_500, 2)];
    let mut posts = Vec::new();
    for photo in &photos {
        posts.push(photo_post(&setup, &author, photo).await);
        node.hold(photo);
    }
    let [first, second] = &photos;
    let off = relayed(&setup, &posts[0], first).await;
    assert_eq!(
        off.assert_problem(StatusCode::NOT_FOUND)["code"],
        "relay_off"
    );
    relay_from(&mut setup, &hosted, node.clone());

    let unknown = relayed(&setup, &ContentId::of(b"none").to_text(), first).await;
    let nothing = unknown.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(nothing["code"], "not_found");
    // At hosted storage, which a viewer reaches directly.
    let here = relayed(&setup, &posts[0], first).await;
    assert_eq!(here.assert_problem(StatusCode::NOT_FOUND), nothing);
    move_photos(&pool).await;
    for (change, back) in [
        (
            "UPDATE media.nodes SET suspended = true",
            "UPDATE media.nodes SET suspended = false",
        ),
        (
            "UPDATE media.manifest_objects SET lost_at = 1",
            "UPDATE media.manifest_objects SET lost_at = NULL",
        ),
        (
            "UPDATE media.manifest_objects SET media_type = 16",
            "UPDATE media.manifest_objects SET media_type = 2",
        ),
        (
            "INSERT INTO media.delisted (content_id)
             SELECT content_id FROM media.manifest_objects",
            "DELETE FROM media.delisted",
        ),
        (
            "INSERT INTO media.known_images (content_id, state, list, category, exact)
             SELECT content_id, 'match', 'test list', 'test', true FROM media.manifest_objects",
            "DELETE FROM media.known_images",
        ),
    ] {
        run(&pool, change).await;
        let reply = relayed(&setup, &posts[0], first).await;
        assert_eq!(
            reply.assert_problem(StatusCode::NOT_FOUND),
            nothing,
            "{change}"
        );
        run(&pool, back).await;
    }
    let other = relayed(&setup, &posts[0], second).await;
    assert_eq!(other.assert_problem(StatusCode::NOT_FOUND), nothing);
    assert_eq!(node.asked(), 0);

    // What the node sends is checked before any of it goes on.
    let found = relayed(&setup, &posts[0], first).await;
    assert_eq!(found.status, StatusCode::OK, "{:?}", found.body);
    let mut altered = first.clone();
    altered[299] ^= 1;
    for answer in [Answer::Bytes(altered), Answer::Absent] {
        node.set(first, answer);
        let reply = relayed(&setup, &posts[0], first).await;
        assert_eq!(reply.assert_problem(StatusCode::NOT_FOUND), nothing);
    }
    node.set(first, Answer::Silence);
    let silent = relayed(&setup, &posts[0], first).await;
    let problem = silent.assert_problem(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(problem["code"], "unavailable");
    assert_eq!(silent.header("retry-after"), "5");

    let asked = node.asked();
    let path = format!("/posts/{}", posts[1]);
    let deleted = setup.call(&author, "DELETE", &path).await;
    assert!(deleted.status.is_success(), "{:?}", deleted.body);
    let gone = relayed(&setup, &posts[1], second).await;
    assert_eq!(gone.assert_problem(StatusCode::NOT_FOUND), nothing);
    assert_eq!(node.asked(), asked);
}

/// No player loads the upload of a video, so it stays between the node and the
/// hub.
#[sqlx::test(migrations = false)]
async fn what_a_player_streams_of_a_video_comes_through_the_hub_and_the_upload_does_not(
    pool: PgPool,
) {
    let (mut setup, hosted, _dir) = start_hosted(&pool, None).await;
    let node = Arc::new(PhotoNode::default());
    relay_from(&mut setup, &hosted, node.clone());
    let author = setup.device().await;
    let photo = png(12_600, 1);
    let post = photo_post(&setup, &author, &photo).await;
    move_photos(&pool).await;
    // The manifest as it is for a video: the upload, and what the hub made of it.
    let upload = ContentId::of(&photo).to_bytes();
    run(&pool, "UPDATE media.manifest_objects SET media_type = 16").await;
    let pieces = [
        (&b"playlist"[..], 19, "application/vnd.apple.mpegurl"),
        (&b"segment"[..], 16, "video/mp4"),
    ];
    for (n, (bytes, code, _)) in (0..).zip(pieces) {
        node.hold(bytes);
        let row = sqlx::query(
            "INSERT INTO media.manifest_objects
                 (manifest_id, position, content_id, size, media_type, role, source)
             SELECT manifest_id, 64 + $5, $1, $2, $3, 4, $4 FROM media.manifests",
        )
        .bind(&ContentId::of(bytes).to_bytes()[..])
        .bind(i64::try_from(bytes.len()).unwrap())
        .bind(code)
        .bind(&upload[..])
        .bind(n);
        row.execute(&pool).await.unwrap();
    }
    for (bytes, _, mime) in pieces {
        let reply = relayed(&setup, &post, bytes).await;
        assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
        assert_eq!(reply.body, bytes);
        assert_eq!(reply.header("content-type"), mime);
    }
    let asked = node.asked();
    let whole = relayed(&setup, &post, &photo).await;
    whole.assert_problem(StatusCode::NOT_FOUND);
    // The video was taken down, so nothing of it goes out.
    let delisted = sqlx::query("INSERT INTO media.delisted (content_id) VALUES ($1)");
    delisted.bind(&upload[..]).execute(&pool).await.unwrap();
    for (bytes, ..) in pieces {
        let reply = relayed(&setup, &post, bytes).await;
        reply.assert_problem(StatusCode::NOT_FOUND);
    }
    assert_eq!(node.asked(), asked);
}

/// Also at a hub without the relay, and while nobody reaches the node. It goes
/// when the photo goes, and for whatever has none there is one answer.
#[sqlx::test(migrations = false)]
async fn the_preview_of_a_photo_on_a_node_shows_as_long_as_the_photo_may(pool: PgPool) {
    let (setup, _hosted, _dir) = start_hosted(&pool, None).await;
    let author = setup.device().await;
    let photos = [png(12_600, 1), png(12_500, 2)];
    let mut posts = Vec::new();
    for photo in &photos {
        posts.push(photo_post(&setup, &author, photo).await);
    }
    // The photo of the second post stands in for the preview of the first.
    give_preview(&pool, &photos[0], &photos[1]).await;
    let read = async |post: usize, photo: &[u8]| {
        let reply = setup.send(get(&preview_path(&posts[post], photo))).await;
        assert_eq!(reply.header("cache-control"), "no-store");
        if reply.status == StatusCode::OK {
            assert_eq!(reply.header("content-type"), "image/webp");
            assert_eq!(reply.body, photos[1]);
            return true;
        }
        let problem = reply.assert_problem(StatusCode::NOT_FOUND);
        assert_eq!(problem["code"], "not_found");
        false
    };
    // Somebody else may keep the photo of a post at the hub on a node.
    assert!(!read(0, &photos[0]).await);
    move_photos(&pool).await;
    run(&pool, "UPDATE media.nodes SET suspended = true").await;
    run(&pool, "UPDATE media.manifest_objects SET lost_at = 1").await;
    assert!(read(0, &photos[0]).await);
    assert!(!read(1, &photos[0]).await);
    assert!(!read(1, &photos[1]).await);
    for (change, back) in [
        (
            "INSERT INTO media.delisted (content_id) SELECT original FROM media.previews",
            "DELETE FROM media.delisted",
        ),
        (
            "INSERT INTO media.known_images (content_id, state, list, category, exact)
             SELECT original, 'match', 'test list', 'test', true FROM media.previews",
            "DELETE FROM media.known_images",
        ),
    ] {
        run(&pool, change).await;
        assert!(!read(0, &photos[0]).await, "{change}");
        run(&pool, back).await;
    }
    let path = format!("/posts/{}", posts[0]);
    let deleted = setup.call(&author, "DELETE", &path).await;
    assert!(deleted.status.is_success(), "{:?}", deleted.body);
    assert!(!read(0, &photos[0]).await);
}
