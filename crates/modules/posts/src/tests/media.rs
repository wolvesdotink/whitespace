//! Races of a post that names a manifest: two copies of one publication,
//! two publications naming one manifest, a publication and a deletion of
//! its manifest, and a publication and a revocation of the manifest's
//! signing key. The order comes from the hooks or from a lock the test
//! holds, as in `concurrency.rs`.

use axum::http::StatusCode;
use sqlx::PgPool;
use tokio::task::JoinHandle;
use ws_protocol::post::AspectRatio;
use ws_protocol::{ContentId, KeyId};

use super::common::*;
use super::gated_site;
use crate::hooks::Point;

async fn join<T>(task: JoinHandle<T>) -> T {
    task.await.unwrap_or_else(|err| panic!("{err}"))
}

fn spawn_publish(site: &Site, creator: &Creator, envelope: &[u8]) -> JoinHandle<Reply> {
    let site = site.clone();
    let account = creator.account;
    let envelope = envelope.to_vec();
    tokio::spawn(async move { site.publish_as(account, &envelope).await })
}

fn spawn_delete_manifest(site: &Site, id: ContentId) -> JoinHandle<bool> {
    let site = site.clone();
    tokio::spawn(async move { site.delete_manifest(&id).await })
}

/// A creator with a manifest the hub accepted at [`START`], listing one 4:5
/// photo, and two posts that name it. The manifest is signed by the
/// creator's key, or by a second device key of `manifest_signer`.
struct Setup {
    quill: Creator,
    manifest_id: ContentId,
    first: Vec<u8>,
    second: Vec<u8>,
}

async fn setup(site: &Site, manifest_signer: Option<u8>) -> Setup {
    let quill = site.creator(account(1), 1).await;
    let signer = Creator {
        account: quill.account,
        key: device_key(manifest_signer.unwrap_or(1)),
    };
    if manifest_signer.is_some() {
        site.add_key(signer.account, signer.key.verifying_key())
            .await;
    }
    let images = [Image::new(1, 1200, 1500)];
    let manifest = signer.manifest(&images);
    let manifest_id = site.accept_manifest(&signer, &manifest, &images).await;
    let block = || images[0].block(AspectRatio::Portrait4x5, "");
    let first = quill.image_post(&manifest, vec![text_block("One."), block()]);
    let second = quill.image_post(&manifest, vec![text_block("Two."), block()]);
    Setup {
        quill,
        manifest_id,
        first,
        second,
    }
}

#[sqlx::test(migrations = false)]
async fn two_copies_of_an_image_post_publish_it_once(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let Setup { quill, first, .. } = setup(&site, None).await;

    let gate = gates.arm(Point::PublishRecorded);
    let one = spawn_publish(&site, &quill, &first);
    gate.reached().await;
    site.set_clock(START + 30).await;
    let two = spawn_publish(&site, &quill, &first);
    site.wait_for_lock_waiters(1).await;
    gate.release();

    let one = join(one).await;
    one.assert_status(StatusCode::CREATED);
    let two = join(two).await;
    two.assert_status(StatusCode::OK);
    assert_eq!(two.record(), one.record());
    assert_eq!(site.rows().await, 1);
    assert_eq!(site.events("posts.post_published").await, 1);
}

/// A publication holds the manifest's lock shared: another publication
/// naming the same manifest does not wait for it.
#[sqlx::test(migrations = false)]
async fn two_posts_naming_one_manifest_publish_side_by_side(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let Setup {
        quill,
        first,
        second,
        ..
    } = setup(&site, None).await;

    let gate = gates.arm(Point::ManifestLocked);
    let one = spawn_publish(&site, &quill, &first);
    gate.reached().await;
    // The first holds the manifest's lock and waits at the gate; the
    // second publishes all the same.
    site.publish(&quill, &second)
        .await
        .assert_status(StatusCode::CREATED);
    gate.release();
    join(one).await.assert_status(StatusCode::CREATED);

    let media_key = ws_posts::HubMediaKey::from_seed(&MEDIA_SEED);
    for envelope in [&first, &second] {
        let read = site.read(&post_id(envelope)).await;
        site.verify_read(&read, media_key.verifying_key(), START)
            .await;
    }
    assert_eq!(site.rows().await, 2);
}

/// A deletion of the manifest that waits for a publication naming it
/// finds the post, and keeps the manifest.
#[sqlx::test(migrations = false)]
async fn a_manifest_deletion_that_waits_for_a_publication_keeps_the_manifest(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let Setup {
        quill,
        first,
        manifest_id,
        ..
    } = setup(&site, None).await;

    let gate = gates.arm(Point::ManifestLocked);
    let publish = spawn_publish(&site, &quill, &first);
    gate.reached().await;
    let delete = spawn_delete_manifest(&site, manifest_id);
    site.wait_for_lock_waiters(1).await;
    gate.release();

    join(publish).await.assert_status(StatusCode::CREATED);
    assert!(!join(delete).await, "the manifest was deleted under a post");
    let media_key = ws_posts::HubMediaKey::from_seed(&MEDIA_SEED);
    let read = site.read(&post_id(&first)).await;
    site.verify_read(&read, media_key.verifying_key(), START)
        .await;
}

/// A publication that waits for a deletion of its manifest finds no
/// manifest, and is refused.
#[sqlx::test(migrations = false)]
async fn a_publication_that_waits_for_a_manifest_deletion_is_refused(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let Setup {
        quill,
        first,
        manifest_id,
        ..
    } = setup(&site, None).await;

    // A deletion holds the manifest's lock exclusively and dropped the
    // envelope, and has not committed.
    let mut deletion = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(MANIFEST_LOCK_CLASS)
        .bind(manifest_lock_key(&manifest_id))
        .execute(&mut *deletion)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("UPDATE test_media.manifests SET envelope = NULL WHERE manifest_id = $1")
        .bind(&manifest_id.to_bytes()[..])
        .execute(&mut *deletion)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let publish = spawn_publish(&site, &quill, &first);
    site.wait_for_lock_waiters(1).await;
    deletion
        .commit()
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    join(publish)
        .await
        .assert_refused(StatusCode::CONFLICT, "manifest_mismatch");
    assert_eq!(site.rows().await, 0);
    assert_eq!(site.events("posts.post_published").await, 0);
}

/// A revocation of the manifest's signing key waits for a publication
/// that holds the key's lock. Its R is the hub clock after the
/// publication: at the manifest's receipt time the hub withholds the post
/// from then on; later, the post stays served.
#[sqlx::test(migrations = false)]
async fn a_revocation_of_the_manifest_signer_that_waits_for_a_publication(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let Setup {
        quill,
        first,
        second,
        ..
    } = setup(&site, Some(5)).await;
    let tablet = key_id_of(5);
    let media_key = ws_posts::HubMediaKey::from_seed(&MEDIA_SEED);

    // Later by the clock than the manifest's receipt: served.
    site.set_clock(START + 1).await;
    let gate = gates.arm(Point::PublishLocked);
    let publish = spawn_publish(&site, &quill, &first);
    gate.reached().await;
    let revoke = {
        let site = site.clone();
        tokio::spawn(async move { site.revoke(tablet).await })
    };
    site.wait_for_lock_waiters(1).await;
    gate.release();
    join(publish).await.assert_status(StatusCode::CREATED);
    assert_eq!(join(revoke).await, START + 1);
    let read = site.read(&post_id(&first)).await;
    site.verify_read(&read, media_key.verifying_key(), START + 1)
        .await;
    // A new post naming the manifest still publishes: the manifest was
    // received before R.
    site.publish(&quill, &second)
        .await
        .assert_status(StatusCode::CREATED);
}

/// A revocation recorded at the manifest's receipt time withholds every
/// post that names it, though the post's own key stands.
#[sqlx::test(migrations = false)]
async fn a_revocation_of_the_manifest_signer_at_its_receipt_withholds_the_post(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let Setup { quill, first, .. } = setup(&site, Some(5)).await;
    let tablet = key_id_of(5);

    let gate = gates.arm(Point::PublishLocked);
    let publish = spawn_publish(&site, &quill, &first);
    gate.reached().await;
    let revoke = {
        let site = site.clone();
        tokio::spawn(async move { site.revoke(tablet).await })
    };
    site.wait_for_lock_waiters(1).await;
    gate.release();
    join(publish).await.assert_status(StatusCode::CREATED);
    assert_eq!(join(revoke).await, START);

    let id = post_id(&first);
    site.read(&id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    assert!(
        site.account_page(quill.account, "")
            .await
            .post_ids()
            .is_empty()
    );
    site.publish(&quill, &first)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
}

/// A publication that waits for a revocation of the manifest's signing
/// key sees R, at its manifest's receipt time, and is refused.
#[sqlx::test(migrations = false)]
async fn a_publication_that_waits_for_a_revocation_of_the_manifest_signer_is_refused(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let Setup { quill, first, .. } = setup(&site, Some(5)).await;
    let tablet = key_id_of(5);

    let mut revocation = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT 1 FROM test_directory.devices WHERE key_id = $1 FOR NO KEY UPDATE")
        .bind(&tablet.as_bytes()[..])
        .execute(&mut *revocation)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let publish = spawn_publish(&site, &quill, &first);
    site.wait_for_lock_waiters(1).await;
    sqlx::query(
        "UPDATE test_directory.devices SET revoked_at = (SELECT value FROM test_directory.clock)
         WHERE key_id = $1",
    )
    .bind(&tablet.as_bytes()[..])
    .execute(&mut *revocation)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    revocation
        .commit()
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    join(publish)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    assert_eq!(site.rows().await, 0);
}

/// The key id of the device key of `seed`.
fn key_id_of(seed: u8) -> KeyId {
    KeyId::of(device_key(seed).verifying_key())
}
