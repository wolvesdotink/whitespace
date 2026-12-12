//! Leases: what the hub signs at registration, when it renews, and when it
//! stops, with the stand-in provider.

mod common;

use axum::http::StatusCode;
use sqlx::PgPool;
use ws_media::{RENEW_INTERVAL_SECS, RENEW_MARGIN_SECS, RENEW_RETRY_MIN_SECS, RenewReport};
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
    assert_eq!(
        site.schedule(&id).await,
        Some((START + 5 + TERM - TERM / 2 - RENEW_MARGIN_SECS, 0))
    );
    assert_eq!(site.storage.retain_until(object_id), Some(START + 5 + TERM));
    assert_eq!(
        site.storage.leases_for(ContentId::of(&envelope)),
        vec![(START + 5, START + 5 + TERM)]
    );
}

#[sqlx::test(migrations = false)]
async fn a_lease_is_renewed_with_margin_before_half_its_term_remains(pool: PgPool) {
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

    // Due the margin before half the term remains: one second before,
    // nothing; at it, a renewal.
    let due = until - TERM / 2 - RENEW_MARGIN_SECS;
    site.set_clock(due - 1).await;
    assert_eq!(site.renew().await, RenewReport::default());
    site.set_clock(due).await;
    assert_eq!(site.renew().await, renewed(1));
    let now = due;
    assert_eq!(site.lease(&id).await, Some((now, now + TERM, true)));
    assert_eq!(site.storage.retain_until(object_id), Some(now + TERM));
    // The renewal stored the clock reading the lease carries.
    assert_eq!(site.stored_clock().await, now);
    // Not due again until the margin before half of the new term.
    let next = now + TERM - TERM / 2 - RENEW_MARGIN_SECS;
    assert_eq!(site.schedule(&id).await, Some((next, 0)));
    site.set_clock(next - 1).await;
    assert_eq!(site.renew().await, RenewReport::default());
    site.set_clock(next + 1).await;
    assert_eq!(site.renew().await, renewed(1));
    assert_eq!(TERM, ws_media::MIN_LEASE_TERM_SECS);
}

/// A lease of the shortest term that becomes due one second after a tick
/// of the renewal loop is renewed at the next tick, still more than a day
/// before it ends, as section 10.4 asks.
#[sqlx::test(migrations = false)]
async fn a_two_day_lease_due_between_ticks_is_renewed_a_day_ahead(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(TERM, 2 * 86_400);
    let until = START + TERM;
    let (due, _) = site.schedule(&id).await.unwrap_or_default();
    let tick = due - 1;
    site.set_clock(tick).await;
    assert_eq!(site.renew().await, RenewReport::default());
    let next_tick = tick + RENEW_INTERVAL_SECS;
    site.set_clock(next_tick).await;
    assert_eq!(site.renew().await, renewed(1));
    assert!(
        next_tick < until - 86_400,
        "{next_tick} is less than a day before {until}"
    );
    assert_eq!(site.lease(&id).await.map(|lease| lease.0), Some(next_tick));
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
    let id = manifest_id(&envelope);
    site.storage.lose(object_id);
    let now = START + TERM / 2;
    site.set_clock(now).await;
    let incomplete = RenewReport {
        incomplete: 1,
        ..RenewReport::default()
    };
    assert_eq!(site.renew().await, incomplete);
    // The provider applied the lease, so the new term is stored. The
    // object is marked lost, the read names no location for it, and the
    // next attempt comes a backoff later, not half a term later.
    assert_eq!(site.lease(&id).await, Some((now, now + TERM, true)));
    assert_eq!(site.lost(&id).await, vec![object_id]);
    assert_eq!(
        site.schedule(&id).await,
        Some((now + RENEW_RETRY_MIN_SECS, 1))
    );
    let view = site.read(&id).await;
    let object_view = &view.assert_status(StatusCode::OK)["objects"][0];
    assert_eq!(object_view["lost"], true);
    assert_eq!(object_view["locations"], serde_json::json!([]));

    // Still absent: the backoff doubles.
    site.set_clock(now + RENEW_RETRY_MIN_SECS).await;
    assert_eq!(site.renew().await, incomplete);
    let second = now + RENEW_RETRY_MIN_SECS;
    assert_eq!(
        site.schedule(&id).await,
        Some((second + 2 * RENEW_RETRY_MIN_SECS, 2))
    );
    // The creator uploads the object again: the next attempt finds it
    // present, clears the mark and brings the location back.
    site.storage.put(&bytes);
    let third = second + 2 * RENEW_RETRY_MIN_SECS;
    site.set_clock(third).await;
    assert_eq!(site.renew().await, renewed(1));
    assert!(site.lost(&id).await.is_empty());
    assert_eq!(
        site.schedule(&id).await,
        Some((third + TERM - TERM / 2 - RENEW_MARGIN_SECS, 0))
    );
    let view = site.read(&id).await;
    let object_view = &view.assert_status(StatusCode::OK)["objects"][0];
    assert_eq!(object_view["lost"], false);
    assert_eq!(object_view["locations"][0]["base_url"], BASE_URL);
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
    // The next attempt comes a backoff later, apart from the retain until.
    assert_eq!(
        site.schedule(&id).await,
        Some((START + TERM / 2 + RENEW_RETRY_MIN_SECS, 1))
    );
    site.storage.state().unavailable = false;
    assert_eq!(site.renew().await, RenewReport::default());
    site.set_clock(START + TERM / 2 + RENEW_RETRY_MIN_SECS)
        .await;
    assert_eq!(site.renew().await, renewed(1));
    assert_eq!(site.schedule(&id).await.map(|s| s.1), Some(0));
}
