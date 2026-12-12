//! Leases: what the hub signs at registration, when it renews, and when it
//! stops, with the stand-in provider.

mod common;

use axum::http::StatusCode;
use sqlx::PgPool;
use ws_media::RenewReport;
use ws_protocol::ContentId;

use common::*;

fn renewed(n: u32) -> RenewReport {
    RenewReport {
        renewed: n,
        ..RenewReport::default()
    }
}

#[sqlx::test(migrations = false)]
async fn a_manifest_without_expiry_gets_a_lease_of_the_term(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    let object_id = site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    let id = manifest_id(&envelope);
    site.set_clock(START + 5).await;
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(
        site.lease(&id).await,
        Some((START + 5, START + 5 + TERM, true))
    );
    assert_eq!(site.storage.retain_until(object_id), Some(START + 5 + TERM));
    assert_eq!(
        site.storage.leases_for(ContentId::of(&envelope)),
        vec![(START + 5, START + 5 + TERM)]
    );
}

#[sqlx::test(migrations = false)]
async fn a_lease_is_renewed_once_half_its_term_remains(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    let object_id = site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let until = START + TERM;

    // Due once the clock reaches the retain until minus half the term:
    // one second before, nothing; at it, a renewal.
    site.set_clock(until - TERM / 2 - 1).await;
    assert_eq!(site.renew().await, RenewReport::default());
    site.set_clock(until - TERM / 2).await;
    assert_eq!(site.renew().await, renewed(1));
    let now = until - TERM / 2;
    assert_eq!(site.lease(&id).await, Some((now, now + TERM, true)));
    assert_eq!(site.storage.retain_until(object_id), Some(now + TERM));
    // The renewal stored the clock reading the lease carries.
    assert_eq!(site.stored_clock().await, now);
    // Not due again until half of the new term has passed.
    site.set_clock(now + TERM / 2 - 1).await;
    assert_eq!(site.renew().await, RenewReport::default());
    site.set_clock(now + TERM / 2 + 1).await;
    assert_eq!(site.renew().await, renewed(1));
    // A renewal comes at least a day before the lease ends: the site's
    // term is the shortest allowed, two days.
    assert_eq!(TERM, ws_media::MIN_LEASE_TERM_SECS);
}

#[sqlx::test(migrations = false)]
async fn a_story_is_never_renewed(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    let object_id = site.storage.put(&bytes);
    let envelope = quill.manifest_with(&[Item::of(&bytes)], START, Some(START + 86_400));
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    site.set_clock(START + 86_399).await;
    assert_eq!(site.renew().await, RenewReport::default());
    assert_eq!(site.storage.retain_until(object_id), Some(START + 86_400));
    assert_eq!(site.storage.leases_for(ContentId::of(&envelope)).len(), 1);
}

#[sqlx::test(migrations = false)]
async fn an_object_of_two_manifests_stays_while_either_is_live(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let shared = object(1, 10);
    let object_id = site.storage.put(&shared);
    let first = quill.manifest(&[&shared]);
    let second = wren.manifest(&[&shared]);
    site.register(&quill, &first)
        .await
        .assert_status(StatusCode::CREATED);
    site.register(&wren, &second)
        .await
        .assert_status(StatusCode::CREATED);
    site.delete(quill.account, &manifest_id(&first))
        .await
        .assert_status(StatusCode::NO_CONTENT);

    // The other account's manifest keeps the object: its lease is renewed,
    // the deleted one's is not.
    let now = START + TERM / 2;
    site.set_clock(now).await;
    assert_eq!(site.renew().await, renewed(1));
    assert_eq!(site.storage.retain_until(object_id), Some(now + TERM));
    assert_eq!(site.storage.leases_for(ContentId::of(&first)).len(), 1);
    assert_eq!(site.storage.leases_for(ContentId::of(&second)).len(), 2);

    // Once it is deleted too, nothing renews the object, and its last
    // lease runs out.
    site.delete(wren.account, &manifest_id(&second))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.set_clock(now + TERM).await;
    assert_eq!(site.renew().await, RenewReport::default());
    assert_eq!(site.storage.retain_until(object_id), Some(now + TERM));
}

#[sqlx::test(migrations = false)]
async fn a_revocation_after_the_receipt_keeps_the_renewals(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    let kept = quill.manifest(&[&bytes]);
    let ended = wren.manifest(&[&bytes]);
    site.register(&quill, &kept)
        .await
        .assert_status(StatusCode::CREATED);
    site.register(&wren, &ended)
        .await
        .assert_status(StatusCode::CREATED);
    // R after the receipt time leaves a manifest live; R at it ends it.
    site.revoke_at(quill.key_id(), START + 1).await;
    site.revoke_at(wren.key_id(), START).await;
    site.set_clock(START + TERM / 2).await;
    assert_eq!(
        site.renew().await,
        RenewReport {
            renewed: 1,
            stopped: 1,
            ..RenewReport::default()
        }
    );
    assert_eq!(
        site.lease(&manifest_id(&ended)).await.map(|l| l.2),
        Some(false)
    );
    site.read(&manifest_id(&kept))
        .await
        .assert_status(StatusCode::OK);
    site.read(&manifest_id(&ended))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "manifest_not_found");
}

#[sqlx::test(migrations = false)]
async fn a_renewal_that_finds_an_object_lost_reports_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    let object_id = site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    site.storage.lose(object_id);
    site.set_clock(START + TERM / 2).await;
    assert_eq!(
        site.renew().await,
        RenewReport {
            incomplete: 1,
            ..RenewReport::default()
        }
    );
    // The lease is still stored as renewed, and stays due no sooner.
    assert_eq!(
        site.lease(&manifest_id(&envelope)).await,
        Some((START + TERM / 2, START + TERM / 2 + TERM, true))
    );
}

#[sqlx::test(migrations = false)]
async fn a_renewal_the_provider_cannot_take_stays_due(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    site.set_clock(START + TERM / 2).await;
    site.storage.state().unavailable = true;
    assert_eq!(
        site.renew().await,
        RenewReport {
            failed: 1,
            ..RenewReport::default()
        }
    );
    assert_eq!(site.lease(&id).await, Some((START, START + TERM, true)));
    site.storage.state().unavailable = false;
    assert_eq!(site.renew().await, renewed(1));
}
