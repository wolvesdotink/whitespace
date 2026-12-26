//! Posts with images: publishing one with its manifest, every refusal of
//! the media checks at its place in the order of section 12.1, the aspect
//! ratio at its edges, the alt text at its limit, and the shape every
//! route serves an image post in.
//!
//! The manifests are recorded by the stand-in of the media module, with
//! the pixel sizes a scan would have found (see `tests/common`). The tests
//! in `bins/ws-api` publish posts over real images through the real media
//! module.

use crate::common;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_protocol::limits::MAX_CLOCK_SKEW_SECS;
use ws_protocol::post::{AspectRatio, Block};
use ws_protocol::{AccountId, ContentId, Derivation, KeyId, MediaType, ObjectEntry, ObjectRole};

/// The verifying key of the hub media key the sites sign with.
fn media_key() -> VerifyingKey {
    TestMediaKey::from_seed(&MEDIA_SEED).verifying_key().clone()
}

/// A text block.
fn text(text: &str) -> Block {
    text_block(text)
}

/// A photo of 1200 by 1500 pixels, which is 4:5.
fn photo(seed: u8) -> Image {
    Image::new(seed, 1200, 1500)
}

/// What every route serves for an image post with `images`, each shown at
/// its size, in the manifest's order.
fn expected_hints(images: &[Image]) -> Value {
    Value::Array(
        images
            .iter()
            .filter_map(|image| {
                let (width, height) = image.size?;
                let hints = hints_for(width, height);
                let [r, g, b] = hints.dominant_colour;
                Some(json!({
                    "original": image.id.to_text(),
                    "width": width,
                    "height": height,
                    "blurhash": hints.blurhash,
                    "dominant_colour": format!("#{r:02x}{g:02x}{b:02x}"),
                    "luminance": hints.luminance,
                }))
            })
            .collect(),
    )
}

#[sqlx::test(migrations = false)]
async fn an_image_post_is_published_and_served_with_its_manifest_on_every_route(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(2);
    site.follow(reader, quill.account).await;
    let images = [photo(1), Image::new(2, 1600, 900)];
    let manifest = quill.manifest(&images);
    let manifest_id = site.accept_manifest(&quill, &manifest, &images).await;
    site.set_clock(START + 10).await;
    let envelope = quill.image_post(
        &manifest,
        vec![
            images[1].block(AspectRatio::Landscape16x9, "A pier at dusk."),
            text("Two views of the lake."),
            images[0].block(AspectRatio::Portrait4x5, ""),
        ],
    );
    let id = post_id(&envelope);

    let published = site.publish(&quill, &envelope).await;
    published.assert_status(StatusCode::CREATED);
    // The record names the manifest with the time the hub received it.
    let record = published.record();
    let (received_at, published_at) = signed_times(&record);
    assert_eq!((received_at, published_at), (START + 10, START + 10));

    // The read route serves the manifest exactly as accepted, and the
    // viewer's check of section 11 passes with it.
    let read = site.read(&id).await;
    let verified = site.verify_read(&read, &media_key(), START + 10).await;
    assert_eq!(
        verified.publication().contents().manifest(),
        Some((manifest_id, ws_protocol::UnixTime::from_secs(START)))
    );
    assert!(verified.manifest().is_some());
    let body = read.assert_status(StatusCode::OK);
    assert_eq!(body["manifest"], json!(b64(&manifest)));
    assert_eq!(body["display_hints"], expected_hints(&images));
    // The directory answers cover the key that signed the manifest.
    assert_eq!(
        body["directory"]["key_standings"].as_array().map(Vec::len),
        Some(1)
    );

    // The lists serve the post in the same shape.
    let mut view = body.clone();
    if let Some(object) = view.as_object_mut() {
        object.remove("directory");
    }
    let page = site.account_page(quill.account, "").await;
    assert_eq!(page.assert_status(StatusCode::OK)["posts"][0], view);
    let feed = site.feed(reader, "").await;
    assert_eq!(feed.assert_status(StatusCode::OK)["posts"][0], view);

    // A text post has no manifest and no hints.
    let plain = quill.post("Only words.");
    site.publish(&quill, &plain)
        .await
        .assert_status(StatusCode::CREATED);
    let body = site.read(&post_id(&plain)).await;
    let body = body.assert_status(StatusCode::OK);
    assert_eq!(body["manifest"], Value::Null);
    assert_eq!(body["display_hints"], json!([]));
}

/// The derivation of a photo comes with its post on every route, and with the
/// certificate of the key that signed it, which is not the one of the record
/// after a rotation. Once no viewer accepts that key, the post is served
/// without it.
#[sqlx::test(migrations = false)]
async fn a_photo_comes_with_its_smaller_versions_while_their_key_holds(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    site.follow(account(2), quill.account).await;
    let images = [photo(1)];
    let manifest = quill.manifest(&images);
    let manifest_id = site.accept_manifest(&quill, &manifest, &images).await;
    let block = images[0].block(AspectRatio::Portrait4x5, "");
    let envelope = quill.image_post(&manifest, vec![block]);
    let published = site.publish(&quill, &envelope).await;
    published.assert_status(StatusCode::CREATED);

    let next = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[0x6e; 32]);
    let next_id = KeyId::of(next.verifying_key());
    let version = ContentId::of(b"smaller");
    let version = ObjectEntry::new(version, 7, MediaType::Jpeg, ObjectRole::Rendition, vec![]);
    let at = ws_protocol::UnixTime::from_secs(START);
    let derivation = Derivation::new(manifest_id, images[0].id, at, vec![version.unwrap()]);
    let derivation = derivation.unwrap().sign(&next).unwrap();
    sqlx::query("INSERT INTO test_media.versions VALUES ($1, $2)")
        .bind(manifest_id.to_bytes().to_vec())
        .bind(derivation.as_bytes())
        .execute(&site.pool)
        .await
        .unwrap();

    let certificate = json!(b64(&TestHubDirectory::certificate(&next_id)));
    let versions = json!([b64(derivation.as_bytes())]);
    for ended in [false, true] {
        if ended {
            site.hub.ended.lock().unwrap().push(next_id);
        }
        let read = site.read(&post_id(&envelope)).await;
        let read = read.assert_status(StatusCode::OK);
        let list = site.account_page(quill.account, "").await;
        let list = list.assert_status(StatusCode::OK);
        let feed = site.feed(account(2), "").await;
        let feed = feed.assert_status(StatusCode::OK);
        for (post, answer) in [
            (read, read),
            (&list["posts"][0], list),
            (&feed["posts"][0], feed),
        ] {
            let expected = if ended { &Value::Null } else { &versions };
            assert_eq!(&post["image_versions"], expected);
            let certificates = answer["directory"]["hub_key_certificates"]
                .as_array()
                .unwrap();
            assert_eq!(certificates.contains(&certificate), !ended);
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_retry_gets_the_first_record_and_two_copies_publish_once(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let images = [photo(1)];
    let manifest = quill.manifest(&images);
    site.accept_manifest(&quill, &manifest, &images).await;
    let envelope = quill.image_post(
        &manifest,
        vec![images[0].block(AspectRatio::Portrait4x5, "")],
    );
    let first = site.publish(&quill, &envelope).await;
    first.assert_status(StatusCode::CREATED);
    site.set_clock(START + 60).await;
    let again = site.publish(&quill, &envelope).await;
    again.assert_status(StatusCode::OK);
    assert_eq!(again.record(), first.record());
    assert_eq!(site.rows().await, 1);
    assert_eq!(site.events("posts.post_published").await, 1);
}

/// Each refusal of a post with media, with its status, alone.
#[sqlx::test(migrations = false)]
async fn every_refusal_of_a_post_with_media(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let images = [photo(1)];
    let block = || images[0].block(AspectRatio::Portrait4x5, "");

    // manifest_mismatch: a manifest the hub never accepted.
    let unknown = quill.manifest(&images);
    site.publish(&quill, &quill.image_post(&unknown, vec![block()]))
        .await
        .assert_refused(StatusCode::CONFLICT, "manifest_mismatch");

    // manifest_mismatch: a manifest its account deleted.
    let deleted = quill.manifest_with(&images, START + 1, None);
    let deleted_id = site.accept_manifest(&quill, &deleted, &images).await;
    assert!(site.delete_manifest(&deleted_id).await);
    site.publish(&quill, &quill.image_post(&deleted, vec![block()]))
        .await
        .assert_refused(StatusCode::CONFLICT, "manifest_mismatch");

    // wrong_account: a manifest of another account, which the hub holds.
    let theirs = wren.manifest(&images);
    site.accept_manifest(&wren, &theirs, &images).await;
    site.publish(&quill, &quill.image_post(&theirs, vec![block()]))
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_account");

    // expiring_manifest: a story's manifest, before its expiry.
    let story = quill.manifest_with(&images, START, Some(START + 86_400));
    site.accept_manifest(&quill, &story, &images).await;
    site.publish(&quill, &quill.image_post(&story, vec![block()]))
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "expiring_manifest");

    // expired: the same kind of manifest once the allowed clock skew
    // after its expiry has passed, and not a second before.
    let ended = quill.manifest_with(&images, START, Some(START + 100));
    site.accept_manifest(&quill, &ended, &images).await;
    let post = quill.image_post(&ended, vec![block()]);
    site.set_clock(START + 100 + MAX_CLOCK_SKEW_SECS - 1).await;
    site.publish(&quill, &post)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "expiring_manifest");
    site.set_clock(START + 100 + MAX_CLOCK_SKEW_SECS).await;
    site.publish(&quill, &post)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "expired");

    // unknown_source: a block that names an object the manifest does not
    // list, and one that names a preview rather than an original.
    let held = quill.manifest_with(&images, START + 2, None);
    site.accept_manifest(&quill, &held, &images).await;
    site.publish(
        &quill,
        &quill.image_post(&held, vec![photo(9).block(AspectRatio::Portrait4x5, "")]),
    )
    .await
    .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "unknown_source");
    let preview = [photo(1), photo(3).role(ObjectRole::Preview)];
    let with_preview = quill.manifest_with(&preview, START + 3, None);
    site.accept_manifest(&quill, &with_preview, &preview).await;
    site.publish(
        &quill,
        &quill.image_post(
            &with_preview,
            vec![
                preview[0].block(AspectRatio::Portrait4x5, ""),
                preview[1].block(AspectRatio::Portrait4x5, ""),
            ],
        ),
    )
    .await
    .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "unknown_source");

    // media_mismatch: an original of a known type that is not an image.
    let video = [photo(4).media_type(MediaType::Mp4)];
    let of_video = quill.manifest_with(&video, START + 4, None);
    site.accept_manifest(&quill, &of_video, &video).await;
    site.publish(
        &quill,
        &quill.image_post(
            &of_video,
            vec![video[0].block(AspectRatio::Portrait4x5, "")],
        ),
    )
    .await
    .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "media_mismatch");

    // unsupported_block: an original of a type this version does not know.
    let unknown_type = [photo(5).media_type(MediaType::Unknown(0x7777))];
    let of_unknown = quill.manifest_with(&unknown_type, START + 5, None);
    site.accept_manifest(&quill, &of_unknown, &unknown_type)
        .await;
    site.publish(
        &quill,
        &quill.image_post(
            &of_unknown,
            vec![
                text("Look."),
                unknown_type[0].block(AspectRatio::Portrait4x5, ""),
            ],
        ),
    )
    .await
    .assert_refused_block(StatusCode::UNPROCESSABLE_ENTITY, "unsupported_block", 1);

    // unused_media: an original no block names.
    let two = [photo(6), photo(7)];
    let of_two = quill.manifest_with(&two, START + 6, None);
    site.accept_manifest(&quill, &of_two, &two).await;
    site.publish(
        &quill,
        &quill.image_post(&of_two, vec![two[0].block(AspectRatio::Portrait4x5, "")]),
    )
    .await
    .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "unused_media");

    // aspect_mismatch: a 4:5 image in a square block, with its index.
    site.publish(
        &quill,
        &quill.image_post(
            &held,
            vec![text("Square?"), images[0].block(AspectRatio::Square, "")],
        ),
    )
    .await
    .assert_refused_block(StatusCode::UNPROCESSABLE_ENTITY, "aspect_mismatch", 1);

    // media_not_scanned: the hub holds no pixel size for the original.
    let old = [photo(8).unscanned()];
    let of_old = quill.manifest_with(&old, START + 7, None);
    site.accept_manifest(&quill, &of_old, &old).await;
    site.publish(
        &quill,
        &quill.image_post(&of_old, vec![old[0].block(AspectRatio::Portrait4x5, "")]),
    )
    .await
    .assert_refused_block(StatusCode::CONFLICT, "media_not_scanned", 0);

    assert_eq!(site.rows().await, 0);
    assert_eq!(site.events("posts.post_published").await, 0);
}

/// Posts with two faults each: the one section 11 and section 12.1 name
/// first decides.
#[sqlx::test(migrations = false)]
async fn the_media_checks_come_at_their_place_in_the_order(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let images = [photo(1)];
    let block = |ratio| images[0].block(ratio, "");
    let manifest = quill.manifest(&images);
    site.accept_manifest(&quill, &manifest, &images).await;
    let unknown = quill.manifest_with(&images, START + 1, None);

    // A signer the hub has no record of, with an unknown manifest: the
    // post's signer first (step 4).
    let stranger = Creator {
        account: quill.account,
        key: device_key(9),
    };
    site.publish(
        &quill,
        &stranger.image_post(&unknown, vec![block(AspectRatio::Portrait4x5)]),
    )
    .await
    .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    // A post of another account with an unknown manifest: the post's
    // account first (step 8).
    let for_wren = quill.sign(
        &ws_protocol::post::Post::new(
            wren.account,
            ws_protocol::UnixTime::from_secs(START),
            Some(ContentId::of(&unknown)),
            vec![block(AspectRatio::Portrait4x5)],
        )
        .unwrap_or_else(|err| panic!("{err}")),
    );
    site.publish(&quill, &for_wren)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_account");
    // A post from the future with an unknown manifest: the time first
    // (step 10 before step 11).
    site.publish(
        &quill,
        &quill.image_post_at(&unknown, vec![block(AspectRatio::Portrait4x5)], START + 301),
    )
    .await
    .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_yet_valid");
    // An unknown manifest and a text that breaks the publish rule: the
    // verification first (step 1 of section 12.1 before step 3).
    site.publish(
        &quill,
        &quill.image_post(
            &unknown,
            vec![block(AspectRatio::Square), text("trailing ")],
        ),
    )
    .await
    .assert_refused(StatusCode::CONFLICT, "manifest_mismatch");
    // A story's manifest that names an object it does not list: the
    // expiry first.
    let story = quill.manifest_with(&images, START + 2, Some(START + 86_400));
    site.accept_manifest(&quill, &story, &images).await;
    site.publish(
        &quill,
        &quill.image_post(&story, vec![photo(9).block(AspectRatio::Portrait4x5, "")]),
    )
    .await
    .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "expiring_manifest");
    // Another account's manifest that does not list the block's original:
    // the account first.
    let theirs = wren.manifest(&images);
    site.accept_manifest(&wren, &theirs, &images).await;
    site.publish(
        &quill,
        &quill.image_post(&theirs, vec![photo(9).block(AspectRatio::Portrait4x5, "")]),
    )
    .await
    .assert_refused(StatusCode::FORBIDDEN, "wrong_account");
    // An image of the wrong shape after a text that breaks the publish
    // rule: the text first (step 3 before step 6).
    site.publish(
        &quill,
        &quill.image_post(
            &manifest,
            vec![text("trailing "), block(AspectRatio::Square)],
        ),
    )
    .await
    .assert_refused_block(StatusCode::UNPROCESSABLE_ENTITY, "invalid_format", 0);
    // An unused original and an image of the wrong shape: unused first
    // (step 5 before step 6).
    let two = [photo(2), photo(3)];
    let of_two = quill.manifest_with(&two, START + 3, None);
    site.accept_manifest(&quill, &of_two, &two).await;
    site.publish(
        &quill,
        &quill.image_post(&of_two, vec![two[0].block(AspectRatio::Square, "")]),
    )
    .await
    .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "unused_media");
    // Step 6 goes block by block: a wrong shape in block 0 before an
    // unscanned image in block 1, and the other way round.
    let mixed = [photo(4), photo(5).unscanned()];
    let of_mixed = quill.manifest_with(&mixed, START + 4, None);
    site.accept_manifest(&quill, &of_mixed, &mixed).await;
    site.publish(
        &quill,
        &quill.image_post(
            &of_mixed,
            vec![
                mixed[0].block(AspectRatio::Square, ""),
                mixed[1].block(AspectRatio::Portrait4x5, ""),
            ],
        ),
    )
    .await
    .assert_refused_block(StatusCode::UNPROCESSABLE_ENTITY, "aspect_mismatch", 0);
    site.publish(
        &quill,
        &quill.image_post(
            &of_mixed,
            vec![
                mixed[1].block(AspectRatio::Square, ""),
                mixed[0].block(AspectRatio::Square, ""),
            ],
        ),
    )
    .await
    .assert_refused_block(StatusCode::CONFLICT, "media_not_scanned", 0);
    assert_eq!(site.rows().await, 0);
}

/// Section 10.5: `w` by `h` matches `a:b` when `2 × |w × b − h × a|` is at
/// most the larger of `a` and `b`.
#[sqlx::test(migrations = false)]
async fn the_aspect_ratio_holds_to_one_rounded_pixel(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let cases: [(AspectRatio, u32, u32, bool); 14] = [
        // Square: only equal sides.
        (AspectRatio::Square, 1000, 1000, true),
        (AspectRatio::Square, 1001, 1000, false),
        // 4:5: |5w − 4h| at most 2.
        (AspectRatio::Portrait4x5, 800, 1000, true),
        (AspectRatio::Portrait4x5, 4, 5, true),
        (AspectRatio::Portrait4x5, 801, 1000, false),
        // 3:4 and 4:3 tell portrait from landscape.
        (AspectRatio::Portrait3x4, 3000, 4000, true),
        (AspectRatio::Landscape4x3, 3000, 4000, false),
        (AspectRatio::Landscape4x3, 4000, 3000, true),
        // 9:16: one side rounded to whole pixels, either way.
        (AspectRatio::Portrait9x16, 607, 1080, true),
        (AspectRatio::Portrait9x16, 608, 1080, true),
        (AspectRatio::Portrait9x16, 606, 1080, false),
        // 16:9: |9w − 16h| at most 8.
        (AspectRatio::Landscape16x9, 1920, 1080, true),
        (AspectRatio::Landscape16x9, 1921, 1080, false),
        // A photo the camera stored as 4000 by 3000 and turned a quarter by
        // its EXIF orientation shows as 3000 by 4000: the hub checks the
        // size as shown, which the scan derives after the orientation.
        (AspectRatio::Landscape4x3, 3000, 4000, false),
    ];
    for (seed, (ratio, width, height, matches)) in (1u8..).zip(cases) {
        let images = [Image::new(seed, width, height)];
        let manifest = quill.manifest_with(&images, START + u64::from(seed), None);
        site.accept_manifest(&quill, &manifest, &images).await;
        let reply = site
            .publish(
                &quill,
                &quill.image_post(&manifest, vec![images[0].block(ratio, "")]),
            )
            .await;
        if matches {
            reply.assert_status(StatusCode::CREATED);
        } else {
            reply.assert_refused_block(StatusCode::UNPROCESSABLE_ENTITY, "aspect_mismatch", 0);
        }
    }
}

/// An alt text of 1500 grapheme clusters passes, and one more is
/// `too_long`, counted in clusters, not in code points or bytes.
#[sqlx::test(migrations = false)]
async fn an_alt_text_may_hold_1500_grapheme_clusters(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    // A thumbs up with a skin tone: two code points, eight bytes, one
    // cluster.
    let cluster = "\u{1f44d}\u{1f3fd}";
    for (seed, count, accepted) in [(1u8, 1500, true), (2, 1501, false)] {
        let images = [photo(seed)];
        let manifest = quill.manifest_with(&images, START + u64::from(seed), None);
        site.accept_manifest(&quill, &manifest, &images).await;
        let alt = cluster.repeat(count);
        let envelope = quill.image_post(
            &manifest,
            vec![
                text("Caption."),
                images[0].block(AspectRatio::Portrait4x5, &alt),
            ],
        );
        let reply = site.publish(&quill, &envelope).await;
        if accepted {
            reply.assert_status(StatusCode::CREATED);
        } else {
            reply.assert_refused_block(StatusCode::UNPROCESSABLE_ENTITY, "too_long", 1);
        }
    }
}

/// A revocation of the manifest's signing key decides by the manifest's
/// receipt time, not the post's.
#[sqlx::test(migrations = false)]
async fn the_manifest_signer_is_checked_at_the_manifest_receipt_time(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    // The manifest is signed by a second device key of the account.
    let tablet = Creator {
        account: quill.account,
        key: device_key(5),
    };
    site.add_key(tablet.account, tablet.key.verifying_key())
        .await;
    let images = [photo(1)];
    let manifest = tablet.manifest(&images);
    site.accept_manifest(&tablet, &manifest, &images).await;
    let envelope = quill.image_post(
        &manifest,
        vec![images[0].block(AspectRatio::Portrait4x5, "")],
    );

    // Revoked after the manifest's receipt: the post publishes, and is
    // served.
    site.set_clock(START + 10).await;
    site.revoke(tablet.key_id()).await;
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let read = site.read(&post_id(&envelope)).await;
    site.verify_read(&read, &media_key(), START + 10).await;
    // A retry is checked with the manifest's receipt time too, and gets
    // the record.
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::OK);

    // Revoked at the manifest's receipt time: refused.
    let phone = Creator {
        account: quill.account,
        key: device_key(6),
    };
    site.add_key(phone.account, phone.key.verifying_key()).await;
    let images = [photo(2)];
    let second = phone.manifest_with(&images, START + 10, None);
    site.accept_manifest(&phone, &second, &images).await;
    site.revoke_at(phone.key_id(), START + 10).await;
    site.publish(
        &quill,
        &quill.image_post(&second, vec![images[0].block(AspectRatio::Portrait4x5, "")]),
    )
    .await
    .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
}

/// The media module asks the posts module before it deletes a manifest: a
/// post that names it keeps it, and once the post is deleted, the manifest
/// can go.
#[sqlx::test(migrations = false)]
async fn a_manifest_a_post_names_stays_until_the_post_is_deleted(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let images = [photo(1)];
    let manifest = quill.manifest(&images);
    let manifest_id = site.accept_manifest(&quill, &manifest, &images).await;
    let envelope = quill.image_post(
        &manifest,
        vec![images[0].block(AspectRatio::Portrait4x5, "")],
    );
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);

    assert!(!site.delete_manifest(&manifest_id).await);
    site.read(&post_id(&envelope))
        .await
        .assert_status(StatusCode::OK);

    site.delete(quill.account, &post_id(&envelope))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert!(site.delete_manifest(&manifest_id).await);
    // The deleted post's id stays refused, now with the manifest gone too:
    // its verification fails first.
    site.publish(&quill, &envelope)
        .await
        .assert_refused(StatusCode::CONFLICT, "manifest_mismatch");
}

/// The rows of a post that names a manifest: the manifest id is kept while
/// the post is, and cleared with it.
#[sqlx::test(migrations = false)]
async fn a_deleted_post_keeps_no_manifest_id(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let images = [photo(1)];
    let manifest = quill.manifest(&images);
    let manifest_id = site.accept_manifest(&quill, &manifest, &images).await;
    let envelope = quill.image_post(
        &manifest,
        vec![images[0].block(AspectRatio::Portrait4x5, "")],
    );
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let named = || async {
        sqlx::query_scalar::<_, Option<Vec<u8>>>("SELECT manifest_id FROM posts.posts")
            .fetch_one(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    };
    assert_eq!(named().await, Some(manifest_id.to_bytes().to_vec()));
    site.delete(quill.account, &post_id(&envelope))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(named().await, None);
    // The media module learns which manifest the post gave up.
    let released = json!({"manifest_id": manifest_id.to_text(), "account": id(quill.account)});
    assert!(
        site.all_events()
            .await
            .contains(&("media.manifest_released".to_owned(), released))
    );
    let _: AccountId = quill.account;
}

/// A post whose manifest the hub no longer holds is withheld from every
/// route. Only an account's erasure gets there: the media module's handler
/// may remove the manifests before this module's handler removes the
/// posts.
#[sqlx::test(migrations = false)]
async fn a_post_whose_manifest_is_gone_is_withheld(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(2);
    site.follow(reader, quill.account).await;
    let images = [photo(1)];
    let manifest = quill.manifest(&images);
    let manifest_id = site.accept_manifest(&quill, &manifest, &images).await;
    let envelope = quill.image_post(
        &manifest,
        vec![images[0].block(AspectRatio::Portrait4x5, "")],
    );
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    sqlx::query("UPDATE test_media.manifests SET envelope = NULL WHERE manifest_id = $1")
        .bind(&manifest_id.to_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    site.read(&post_id(&envelope))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    assert!(
        site.account_page(quill.account, "")
            .await
            .post_ids()
            .is_empty()
    );
    assert!(site.feed(reader, "").await.post_ids().is_empty());
}
