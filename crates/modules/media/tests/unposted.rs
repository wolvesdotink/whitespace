//! Manifests that nobody published with.

use crate::common;

use axum::http::StatusCode;
use sqlx::PgPool;
use ws_core::Module;
use ws_media::{Media, UNPOSTED_SECS};
use ws_protocol::ContentId;

use common::*;

#[sqlx::test(migrations = false)]
async fn a_manifest_goes_once_nobody_can_publish_with_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let mut ids = Vec::new();
    for (seed, expiry) in [(1, None), (2, Some(START + 86_400)), (3, None)] {
        let photo = object(seed, 100);
        site.storage.put(&photo);
        let envelope = quill.manifest_with(&[Item::of(&photo)], START, expiry);
        site.register(&quill, &envelope)
            .await
            .assert_status(StatusCode::CREATED);
        ids.push(ContentId::of(&envelope));
    }
    let [photo, story, posted] = ids[..] else {
        panic!("three manifests")
    };
    site.name_manifest(&posted, true).await;
    let due = START + UNPOSTED_SECS;
    site.set_clock(due - 1).await;
    assert_eq!(site.renew().await.unposted, 0);

    // A module that cannot say who needs them loses nobody a photo. The hub
    // asks again an hour later.
    for (at, from, to) in [(due, "names", "gone"), (due + 3600, "gone", "names")] {
        site.set_clock(at).await;
        assert_eq!(site.events("media.manifest_deleted").await, 0);
        let rename = format!("ALTER TABLE test_posts.{from} RENAME TO {to}");
        sqlx::query(sqlx::AssertSqlSafe(rename))
            .execute(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let gone = if to == "gone" { 0 } else { 2 };
        assert_eq!(site.renew().await.unposted, gone);
    }
    let deleted = [(&photo, true), (&story, true), (&posted, false)];
    for (id, deleted) in deleted {
        let read = site.read(&id.to_text()).await;
        assert_eq!(read.status == StatusCode::OK, !deleted, "{id}");
    }
    assert_eq!(site.events("media.manifest_deleted").await, 2);
}

/// The hub cannot say how long nobody published with those it already has.
#[sqlx::test(migrations = false)]
async fn the_manifests_before_the_upgrade_wait_from_the_upgrade_on(pool: PgPool) {
    let migrations = Media::new().migrations();
    let earlier = |m: &&ws_core::Migration| m.name() != "when to ask who needs a manifest";
    let before: Vec<_> = migrations.iter().take_while(earlier).copied().collect();
    let migrate = async |migrations: &[ws_core::Migration]| {
        ws_core::migrate(&pool, "media", migrations)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    };
    ws_core::migrate_core_through(&pool, i64::MAX)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    migrate(&before).await;
    sqlx::query(
        "INSERT INTO media.manifests (manifest_id, account, signer_key_id, received_at, envelope)
         VALUES (decode(repeat('01', 33), 'hex'), decode(repeat('02', 16), 'hex'),
                 decode(repeat('03', 32), 'hex'), 100, 'signed')",
    )
    .execute(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    migrate(&migrations).await;
    let waits: bool = sqlx::query_scalar(
        "SELECT ask_at - extract(epoch FROM now()) BETWEEN $1 - 600 AND $1 + 1 FROM media.manifests",
    )
    .bind(i64::try_from(UNPOSTED_SECS).unwrap_or(0))
    .fetch_one(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert!(waits);
}
