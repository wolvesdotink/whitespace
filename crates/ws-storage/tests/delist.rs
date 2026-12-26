//! Delist pages, sections 16.2 and 16.3, and the delist feed of section
//! 7.1 of the HTTP binding: a provider records a delisting only from a page
//! it verified, and keeps its cursor durably.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

use crate::common;

use common::*;
use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{ContentId, ProviderId};
use ws_storage::rules::DELIST_ALERT_SECS;
use ws_storage::{Cutoffs, HubKeys};

async fn cursor(f: &Fixture) -> u64 {
    f.provider.delist_status().await.unwrap().cursor
}

#[sqlx::test(migrations = false)]
async fn a_verified_page_delists_and_moves_the_cursor(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let a = f.put(&object(1, 100)).await;
    let b = f.put(&object(2, 100)).await;
    let kept = f.put(&object(3, 100)).await;
    assert_eq!(cursor(&f).await, 0);

    let applied = f
        .provider
        .apply_delist_page(0, &f.page(0, &[a, b], true))
        .await
        .unwrap();
    assert_eq!((applied.next, applied.delisted), (2, 2));
    assert!(applied.more && applied.cursor_stored);
    assert_eq!(cursor(&f).await, 2);
    assert_eq!(code(f.read(a).await), "not_found");
    assert_eq!(code(f.read(b).await), "not_found");
    f.read(kept).await.unwrap();
    // The bytes go in a task of their own after the page; a sweep waits
    // for whatever is left. Then the bytes are gone, and a new upload is
    // refused.
    f.provider.sweep().await.unwrap();
    assert_eq!(f.files().objects.len(), 1);
    let again = object(1, 100);
    assert_eq!(code(f.upload(&f.grant(&again), &again).await), "delisted");

    // An empty page leaves the cursor where it is.
    let applied = f
        .provider
        .apply_delist_page(2, &f.page(2, &[], false))
        .await
        .unwrap();
    assert_eq!(
        (applied.next, applied.delisted, applied.more),
        (2, 0, false)
    );
    assert_eq!(cursor(&f).await, 2);
}

#[sqlx::test(migrations = false)]
async fn a_page_that_fails_verification_changes_nothing(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let id = f.put(&object(1, 100)).await;
    let forger = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let now = f.now();
    let other = ProviderId::from_bytes([9; 32]);
    let mut tampered = f.page(0, &[id], false);
    let last = tampered.len() - 1;
    tampered[last] ^= 1;
    let cases: Vec<(&str, Vec<u8>)> = vec![
        // Signed by a key that is not the hub grant key.
        (
            "wrong_signer",
            f.page_with(f.provider_id, 0, 1, now, false, &[id], &forger),
        ),
        // The right signer, but the signature does not verify.
        ("bad_signature", tampered),
        (
            "wrong_provider",
            f.page_with(other, 0, 1, now, false, &[id], &f.hub),
        ),
        // A page for another cursor than the one the provider asked with.
        (
            "cursor_mismatch",
            f.page_with(f.provider_id, 5, 6, now, false, &[id], &f.hub),
        ),
        (
            "not_yet_valid",
            f.page_with(f.provider_id, 0, 1, t(T0 + 301), false, &[id], &f.hub),
        ),
        (
            "expired",
            f.page_with(f.provider_id, 0, 1, t(T0 - 900), false, &[id], &f.hub),
        ),
        ("malformed", b"not a page".to_vec()),
    ];
    for (expected, page) in cases {
        let result = f.provider.apply_delist_page(0, &page).await;
        assert_eq!(code(result), expected);
        assert_eq!(cursor(&f).await, 0, "{expected}");
        f.read(id).await.unwrap();
    }
    // The oldest page that still counts as fresh.
    let oldest = f.page_with(f.provider_id, 0, 1, t(T0 - 899), false, &[id], &f.hub);
    f.provider.apply_delist_page(0, &oldest).await.unwrap();
    assert_eq!(code(f.read(id).await), "not_found");
}

#[sqlx::test(migrations = false)]
async fn a_retired_key_signs_pages_until_its_cut_off_for_pages(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let current = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    // Grants and leases would still pass; only the page cut-off counts.
    let keys = HubKeys::new(current.verifying_key().clone())
        .with_retired(
            f.hub.verifying_key().clone(),
            t(T0),
            Cutoffs {
                grants: t(T0 + 3900),
                leases: t(T0 + 3900),
                delist_pages: t(T0 + 900),
            },
        )
        .unwrap();
    let p = f.with_keys(keys).await;
    let a = ContentId::of(b"a");
    let b = ContentId::of(b"b");
    f.clock.set(t(T0 + 899));
    let page = f.page(0, &[a], false);
    assert_eq!(p.apply_delist_page(0, &page).await.unwrap().next, 1);
    f.clock.set(t(T0 + 900));
    let page = f.page(1, &[b], false);
    assert_eq!(code(p.apply_delist_page(1, &page).await), "wrong_signer");
    assert_eq!(p.delist_status().await.unwrap().cursor, 1);
}

#[sqlx::test(migrations = false)]
async fn the_cursor_survives_a_restart_and_never_moves_back(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let ids: Vec<ContentId> = (0..3u8).map(|i| ContentId::of(&[i])).collect();
    f.provider
        .apply_delist_page(0, &f.page(0, &ids, false))
        .await
        .unwrap();
    f.restart_and_recover().await;
    assert_eq!(cursor(&f).await, 3);

    // A page for an older cursor, applied after the cursor moved on, as by
    // another process, records its true delistings but leaves the cursor.
    let applied = f
        .provider
        .apply_delist_page(0, &f.page(0, &ids[..1], true))
        .await
        .unwrap();
    assert!(!applied.cursor_stored);
    assert_eq!(cursor(&f).await, 3);

    // Only an explicit reset goes back to 0.
    f.provider.reset_delist_cursor().await.unwrap();
    assert_eq!(cursor(&f).await, 0);
    // A lost cursor starts at 0 too.
    f.sql_count("WITH d AS (DELETE FROM storage.delist_feed RETURNING 1) SELECT count(*) FROM d")
        .await;
    assert_eq!(cursor(&f).await, 0);
}

#[sqlx::test(migrations = false)]
async fn the_alert_comes_after_half_an_hour_without_a_fresh_page(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let status = f.provider.delist_status().await.unwrap();
    assert_eq!(status.fresh_since, t(T0));
    assert!(!status.stale);
    f.clock.set(t(T0 + DELIST_ALERT_SECS - 1));
    assert!(!f.provider.delist_status().await.unwrap().stale);
    f.clock.set(t(T0 + DELIST_ALERT_SECS));
    assert!(f.provider.delist_status().await.unwrap().stale);

    // A page that fails verification is no fresh page.
    let stale_page = f.page_with(f.provider_id, 0, 0, t(T0), false, &[], &f.hub);
    assert_eq!(
        code(f.provider.apply_delist_page(0, &stale_page).await),
        "expired"
    );
    assert!(f.provider.delist_status().await.unwrap().stale);

    // A fresh empty page is.
    f.provider
        .apply_delist_page(0, &f.page(0, &[], false))
        .await
        .unwrap();
    let status = f.provider.delist_status().await.unwrap();
    assert_eq!(status.fresh_since, t(T0 + DELIST_ALERT_SECS));
    assert!(!status.stale);

    // The alert counts by the provider clock, which never goes back.
    f.clock.set(t(T0));
    let status = f.provider.delist_status().await.unwrap();
    assert_eq!(status.clock, t(T0 + DELIST_ALERT_SECS));
    assert!(!status.stale);
}
