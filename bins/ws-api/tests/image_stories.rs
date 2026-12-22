//! Image stories with the real identity, directory and media modules: a
//! story with a fresh expiring 9:16 manifest is published and served with
//! its manifest, display hints and delisted objects, and each refusal of
//! section 10 for an image story at its edge.

mod common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex};
use common::images::png;
use common::storage::{self, grant, upload_and_register};
use common::{Reply, get};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::post::{AspectRatio, ImageBlock};
use ws_protocol::story::{Story, StoryContent};
use ws_protocol::{ContentId, Manifest, MediaType, ObjectEntry, ObjectRole, ProviderId, UnixTime};

fn image_content(manifest_id: ContentId, photo_id: ContentId) -> StoryContent {
    let image = ImageBlock::new(photo_id, AspectRatio::Portrait9x16, "A lake at dawn.")
        .unwrap_or_else(|err| panic!("{err}"));
    StoryContent::Image {
        manifest: manifest_id,
        image,
    }
}

fn sign_story(device: &Device, created_at: u64, content: StoryContent) -> Vec<u8> {
    Story::new(device.account, UnixTime::from_secs(created_at), content)
        .and_then(|story| story.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec()
}

fn id(envelope: &[u8]) -> String {
    ContentId::of(envelope).to_text()
}

async fn put(setup: &Setup, device: &Device, envelope: &[u8]) -> Reply {
    let body = json!({ "story": URL_SAFE_NO_PAD.encode(envelope) }).to_string();
    let path = format!("/stories/{}", id(envelope));
    setup.send(setup.signed(device, "PUT", &path, &body)).await
}

async fn live(setup: &Setup, device: &Device) -> Value {
    let path = format!("/stories/by-account/{}", hex(device.account.as_bytes()));
    let reply = setup.send(get(&path)).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    reply.json()
}

/// Registers a manifest with an expiry time for a story, returning its id
/// and the content id of the photo.
async fn story_manifest(setup: &Setup, device: &Device, photo: &[u8]) -> (ContentId, ContentId) {
    let photo_id = ContentId::of(photo);
    let (grant_b64, _) = grant(setup, device, photo).await;
    let envelope = URL_SAFE_NO_PAD
        .decode(&grant_b64)
        .unwrap_or_else(|err| panic!("{err}"));

    // Upload the photo.
    use axum::body::Body;
    use axum::http::{Request, header};
    use ws_protocol::http::{GRANT_HEADER, encode_grant_header};
    let upload = Request::post(format!("{}/v1/uploads", ws_api::config::STORAGE_PATH))
        .header(
            GRANT_HEADER,
            encode_grant_header(&envelope).unwrap_or_else(|err| panic!("{err}")),
        )
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, photo.len())
        .body(Body::from(photo.to_vec()))
        .unwrap_or_else(|err| panic!("{err}"));
    let reply = setup.send(upload).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);

    // Register a manifest with an expiry time.
    // check-allow(test-clock): the manifest's created at and expires at are set by hand.
    let now = common::devices::now();
    let entry = ObjectEntry::new(
        photo_id,
        u64::try_from(photo.len()).unwrap_or(0),
        MediaType::Png,
        ObjectRole::Original,
        vec![ProviderId::from_bytes(storage::PROVIDER)],
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let manifest = Manifest::new(device.account, now, vec![entry])
        .and_then(|m| m.with_expiry(UnixTime::from_secs(now.as_secs() + 86400)))
        .and_then(|m| m.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"));
    let manifest_id = ContentId::of(manifest.as_bytes());
    let body = json!({ "manifest": URL_SAFE_NO_PAD.encode(manifest.as_bytes()) }).to_string();
    let path = format!("/media/manifests/{}", manifest_id.to_text());
    let reply = setup.send(setup.signed(device, "PUT", &path, &body)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    (manifest_id, photo_id)
}

/// A 9:16 PNG: 64 pixels wide, 114 rows tall.
fn photo_9x16() -> Vec<u8> {
    png(22090, 1)
}

/// A 1:1 PNG: 64 pixels wide, 64 rows tall.
fn photo_square() -> Vec<u8> {
    png(12440, 2)
}

#[sqlx::test(migrations = false)]
async fn an_image_story_is_published_and_served_with_its_manifest(pool: PgPool) {
    let (setup, _hosted, _dir) = storage::start_hosted(&pool, None).await;
    let quill = setup.device().await;
    let photo = photo_9x16();
    let (manifest_id, photo_id) = story_manifest(&setup, &quill, &photo).await;

    // Publish the image story.
    let at = common::devices::now().as_secs();
    let content = image_content(manifest_id, photo_id);
    let envelope = sign_story(&quill, at, content);
    let reply = put(&setup, &quill, &envelope).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    let published = reply.json();
    assert_eq!(published["story_id"], id(&envelope));
    assert!(published["publication"].is_string());

    // The read serves the manifest envelope, display hints and delisted.
    let page = live(&setup, &quill).await;
    let stories = page["stories"]
        .as_array()
        .unwrap_or_else(|| panic!("no stories"));
    assert_eq!(stories.len(), 1);
    let story = &stories[0];
    assert_eq!(story["story_id"], id(&envelope));
    assert!(story["manifest"].is_string(), "manifest is served");
    let hints = story["display_hints"]
        .as_array()
        .unwrap_or_else(|| panic!("no display_hints"));
    assert_eq!(hints.len(), 1);
    assert_eq!(hints[0]["original"], photo_id.to_text());
    assert!(hints[0]["width"].as_u64().unwrap_or(0) > 0);
    assert!(hints[0]["height"].as_u64().unwrap_or(0) > 0);
    assert!(hints[0]["blurhash"].is_string());
    let delisted = story["delisted"]
        .as_array()
        .unwrap_or_else(|| panic!("no delisted"));
    assert!(delisted.is_empty());
}

#[sqlx::test(migrations = false)]
async fn an_image_story_is_refused_for_each_media_check(pool: PgPool) {
    let (setup, _hosted, _dir) = storage::start_hosted(&pool, None).await;
    let quill = setup.device().await;
    let other = setup.device().await;
    let at = common::devices::now().as_secs();

    // A good 9:16 photo and manifest for the base case.
    let photo = photo_9x16();
    let (manifest_id, photo_id) = story_manifest(&setup, &quill, &photo).await;

    // A manifest without an expiry time (a post's manifest).
    let (lasting_id, _) = {
        let photo2 = png(22090, 3);
        let photo2_id = ContentId::of(&photo2);
        let id = upload_and_register(
            &setup,
            &quill,
            &grant(&setup, &quill, &photo2).await.0,
            &photo2,
        )
        .await;
        (
            ContentId::from_text(&id).unwrap_or_else(|e| panic!("{e}")),
            photo2_id,
        )
    };

    // A manifest of another account.
    let other_photo = photo_9x16();
    let (other_manifest_id, other_photo_id) = story_manifest(&setup, &other, &other_photo).await;

    // A square photo (not 9:16) with its manifest.
    let square = photo_square();
    let (square_manifest_id, square_photo_id) = {
        let square_id = ContentId::of(&square);
        let (grant_b64, _) = grant(&setup, &quill, &square).await;

        use axum::body::Body;
        use axum::http::{Request, header};
        use ws_protocol::http::{GRANT_HEADER, encode_grant_header};
        let envelope = URL_SAFE_NO_PAD
            .decode(&grant_b64)
            .unwrap_or_else(|err| panic!("{err}"));
        let upload = Request::post(format!("{}/v1/uploads", ws_api::config::STORAGE_PATH))
            .header(
                GRANT_HEADER,
                encode_grant_header(&envelope).unwrap_or_else(|err| panic!("{err}")),
            )
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::CONTENT_LENGTH, square.len())
            .body(Body::from(square.to_vec()))
            .unwrap_or_else(|err| panic!("{err}"));
        let reply = setup.send(upload).await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);

        let now = common::devices::now();
        let entry = ObjectEntry::new(
            square_id,
            u64::try_from(square.len()).unwrap_or(0),
            MediaType::Png,
            ObjectRole::Original,
            vec![ProviderId::from_bytes(storage::PROVIDER)],
        )
        .unwrap_or_else(|err| panic!("{err}"));
        let manifest = Manifest::new(quill.account, now, vec![entry])
            .and_then(|m| m.with_expiry(UnixTime::from_secs(now.as_secs() + 86400)))
            .and_then(|m| m.sign(&quill.key))
            .unwrap_or_else(|err| panic!("{err}"));
        let mid = ContentId::of(manifest.as_bytes());
        let body = json!({ "manifest": URL_SAFE_NO_PAD.encode(manifest.as_bytes()) }).to_string();
        let path = format!("/media/manifests/{}", mid.to_text());
        let reply = setup.send(setup.signed(&quill, "PUT", &path, &body)).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        (mid, square_id)
    };

    // A manifest with two originals.
    let (two_originals_id, _) = {
        let photo_a = png(22090, 4);
        let photo_b = png(22090, 5);
        let (grant_a, _) = grant(&setup, &quill, &photo_a).await;
        let (grant_b, _) = grant(&setup, &quill, &photo_b).await;

        use axum::body::Body;
        use axum::http::{Request, header};
        use ws_protocol::http::{GRANT_HEADER, encode_grant_header};
        for (g, bytes) in [(&grant_a, &photo_a), (&grant_b, &photo_b)] {
            let envelope = URL_SAFE_NO_PAD
                .decode(g)
                .unwrap_or_else(|err| panic!("{err}"));
            let upload = Request::post(format!("{}/v1/uploads", ws_api::config::STORAGE_PATH))
                .header(
                    GRANT_HEADER,
                    encode_grant_header(&envelope).unwrap_or_else(|err| panic!("{err}")),
                )
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(header::CONTENT_LENGTH, bytes.len())
                .body(Body::from(bytes.to_vec()))
                .unwrap_or_else(|err| panic!("{err}"));
            let reply = setup.send(upload).await;
            assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
        }

        let now = common::devices::now();
        let entries = vec![
            ObjectEntry::new(
                ContentId::of(&photo_a),
                u64::try_from(photo_a.len()).unwrap_or(0),
                MediaType::Png,
                ObjectRole::Original,
                vec![ProviderId::from_bytes(storage::PROVIDER)],
            )
            .unwrap_or_else(|err| panic!("{err}")),
            ObjectEntry::new(
                ContentId::of(&photo_b),
                u64::try_from(photo_b.len()).unwrap_or(0),
                MediaType::Png,
                ObjectRole::Original,
                vec![ProviderId::from_bytes(storage::PROVIDER)],
            )
            .unwrap_or_else(|err| panic!("{err}")),
        ];
        let manifest = Manifest::new(quill.account, now, entries)
            .and_then(|m| m.with_expiry(UnixTime::from_secs(now.as_secs() + 86400)))
            .and_then(|m| m.sign(&quill.key))
            .unwrap_or_else(|err| panic!("{err}"));
        let mid = ContentId::of(manifest.as_bytes());
        let body = json!({ "manifest": URL_SAFE_NO_PAD.encode(manifest.as_bytes()) }).to_string();
        let path = format!("/media/manifests/{}", mid.to_text());
        let reply = setup.send(setup.signed(&quill, "PUT", &path, &body)).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        (mid, ContentId::of(&photo_a))
    };

    let cases: &[(&str, StoryContent, StatusCode, &str)] = &[
        (
            "no manifest published",
            image_content(ContentId::of(b"absent"), ContentId::of(b"photo")),
            StatusCode::BAD_REQUEST,
            "manifest_mismatch",
        ),
        (
            "a manifest without an expiry time",
            {
                let image = ImageBlock::new(ContentId::of(b"photo"), AspectRatio::Portrait9x16, "")
                    .unwrap_or_else(|err| panic!("{err}"));
                StoryContent::Image {
                    manifest: lasting_id,
                    image,
                }
            },
            StatusCode::UNPROCESSABLE_ENTITY,
            "lasting_manifest",
        ),
        (
            "another account's manifest",
            image_content(other_manifest_id, other_photo_id),
            StatusCode::FORBIDDEN,
            "wrong_account",
        ),
        (
            "a square original (not 9:16)",
            {
                let image = ImageBlock::new(square_photo_id, AspectRatio::Portrait9x16, "")
                    .unwrap_or_else(|err| panic!("{err}"));
                StoryContent::Image {
                    manifest: square_manifest_id,
                    image,
                }
            },
            StatusCode::UNPROCESSABLE_ENTITY,
            "aspect_mismatch",
        ),
        (
            "a manifest with two originals",
            image_content(two_originals_id, ContentId::of(&png(22090, 4))),
            StatusCode::UNPROCESSABLE_ENTITY,
            "unused_media",
        ),
    ];

    for (label, content, expected_status, expected_code) in cases {
        let envelope = sign_story(&quill, at, content.clone());
        let reply = put(&setup, &quill, &envelope).await;
        assert_eq!(
            reply.assert_problem(*expected_status)["code"],
            *expected_code,
            "{label}"
        );
    }

    // The good case still passes.
    let good = sign_story(&quill, at, image_content(manifest_id, photo_id));
    let reply = put(&setup, &quill, &good).await;
    assert_eq!(
        reply.status,
        StatusCode::CREATED,
        "the good case: {:?}",
        reply.body
    );
}
