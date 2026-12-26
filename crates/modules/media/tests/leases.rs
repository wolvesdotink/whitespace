//! Leases: what the hub signs at registration, when it renews, and when it
//! stops, with the stand-in provider.

use crate::common;

use axum::http::StatusCode;
use sqlx::PgPool;
use ws_media::{
    RENEW_INTERVAL_SECS, RENEW_MARGIN_SECS, RENEW_RETRY_MAX_SECS, RENEW_RETRY_MIN_SECS, RenewReport,
};
use ws_protocol::ContentId;
use ws_protocol::limits::MAX_DERIVED_OBJECTS;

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
    // One lease, of the term.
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
    // Only the lease of the registration.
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

/// Renewals that keep failing, from the first one on, until the
/// acknowledged retain until passes: the read stops naming the location at
/// that point and marks the object unconfirmed, not lost. A renewal the
/// provider acknowledges brings the location back.
#[sqlx::test(migrations = false)]
async fn an_object_is_unconfirmed_once_its_acknowledged_retention_passes(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    site.storage.state().refusing = Some("unavailable");
    let failed = RenewReport {
        failed: 1,
        ..RenewReport::default()
    };
    let mut now = START + TERM / 2 - RENEW_MARGIN_SECS;
    while now < START + TERM {
        site.set_clock(now).await;
        assert_eq!(site.renew().await, failed);
        let (next, _) = site.schedule(&id).await.unwrap_or_default();
        now = next;
    }
    let object_at = |at: u64| {
        let site = &site;
        let id = id.clone();
        async move {
            site.set_clock(at).await;
            let view = site.read(&id).await;
            view.assert_status(StatusCode::OK)["objects"][0].clone()
        }
    };
    // One second before the acknowledged retain until: still named.
    let before = object_at(START + TERM - 1).await;
    assert_eq!(before["locations"][0]["base_url"], BASE_URL);
    assert_eq!(before["unconfirmed"], false);
    // At it: no location, unconfirmed, and not reported lost.
    let at = object_at(START + TERM).await;
    assert_eq!(at["locations"], serde_json::json!([]));
    assert_eq!(at["unconfirmed"], true);
    assert_eq!(at["lost"], false);

    site.storage.state().refusing = None;
    let (next, _) = site.schedule(&id).await.unwrap_or_default();
    site.set_clock(next.max(START + TERM)).await;
    assert_eq!(site.renew().await, renewed(1));
    let after = object_at(next.max(START + TERM)).await;
    assert_eq!(after["locations"][0]["base_url"], BASE_URL);
    assert_eq!(after["unconfirmed"], false);
}

/// The provider refuses the lease for the account's byte limit: the
/// registration gets `storage_full` and records nothing, and the provider
/// changed nothing.
#[sqlx::test(migrations = false)]
async fn a_lease_refused_for_the_byte_limit_refuses_the_registration(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    site.storage.state().refusing = Some("storage_full");
    site.register(&quill, &envelope)
        .await
        .assert_refused(StatusCode::CONFLICT, "storage_full");
    assert_eq!(site.rows().await, 0);
    assert!(site.storage.leases_for(ContentId::of(&envelope)).is_empty());

    // Space freed, the same manifest registers.
    site.storage.state().refusing = None;
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
}

/// A registration that fails for a missing object leaves no hold: the
/// provider applies its lease only if every object is present, so the
/// present object keeps the retention it had and nothing is charged for
/// the refused manifest.
#[sqlx::test(migrations = false)]
async fn a_registration_refused_for_a_missing_object_applies_no_lease(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let present = object(1, 10);
    let missing = object(2, 10);
    site.storage.put(&present);
    let missing_id = site.storage.put(&missing);
    // A first manifest gets both objects verified, so a later one skips
    // the fetch and finds the loss only at the lease.
    site.register(&quill, &quill.manifest(&[&present, &missing]))
        .await
        .assert_status(StatusCode::CREATED);
    site.storage.lose(missing_id);
    site.set_clock(START + 10).await;
    let other = quill.manifest(&[&present, &missing]);
    site.register(&quill, &other).await.assert_refused_objects(
        StatusCode::CONFLICT,
        "objects_missing",
        &[missing_id],
    );
    assert!(site.storage.leases_for(ContentId::of(&other)).is_empty());
    assert_eq!(
        site.storage.retain_until(ContentId::of(&present)),
        Some(START + TERM)
    );
    assert_eq!(site.rows().await, 1);
}

/// A provider that applied a conditional lease and reports an object
/// absent has created holds, so the hub must not answer `objects_missing`,
/// which promises that no hold was created. It fails the registration as
/// a storage failure and records nothing.
#[sqlx::test(migrations = false)]
async fn an_applied_conditional_lease_that_reports_an_object_absent_is_a_failure(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    let id = site.storage.put(&bytes);
    site.storage.state().absent_after_decision.push(id);
    site.register(&quill, &quill.manifest(&[&bytes]))
        .await
        .assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(site.rows().await, 0);
}

/// The operator lowers the lease term and restarts the hub. A renewal at
/// the new term would not extend the stored lease, so the hub delivers
/// nothing and schedules the next attempt from the stored retain until.
#[sqlx::test(migrations = false)]
async fn a_lower_term_after_a_restart_defers_the_renewal(pool: PgPool) {
    let long = 5 * TERM;
    let site = Site::build(
        pool.clone(),
        |media| media,
        Some(ws_media::Limits {
            lease_term_secs: long,
            ..ws_media::Limits::default()
        }),
    )
    .await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let until = START + long;
    let due = until - long / 2 - RENEW_MARGIN_SECS;
    drop(site);

    // The restart, with the shortest term.
    let site = Site::start(pool).await;
    site.storage.put(&bytes);
    site.set_clock(due).await;
    assert_eq!(
        site.renew().await,
        RenewReport {
            deferred: 1,
            ..RenewReport::default()
        }
    );
    assert!(site.storage.leases_for(ContentId::of(&envelope)).is_empty());
    let next = until - TERM / 2 - RENEW_MARGIN_SECS;
    assert_eq!(site.schedule(&id).await, Some((next, 0)));
    assert_eq!(site.lease(&id).await, Some((START, until, true)));
    // Once the new term extends the lease, the renewal delivers it.
    site.set_clock(next - 1).await;
    assert_eq!(site.renew().await, RenewReport::default());
    site.set_clock(next).await;
    assert_eq!(site.renew().await, renewed(1));
    assert_eq!(site.lease(&id).await, Some((next, next + TERM, true)));
}

/// A lease with a lost object, after the operator lowered the term and
/// restarted the hub. A lease of the new term extends nothing, and the
/// renewal still rechecks presence on the backoff of an incomplete
/// renewal, at most [`RENEW_RETRY_MAX_SECS`] apart. Once the bytes are
/// back, it restores the location and returns to the schedule of the
/// stored retain until.
#[sqlx::test(migrations = false)]
async fn a_lower_term_keeps_rechecking_a_lost_object(pool: PgPool) {
    let long = 5 * TERM;
    let site = Site::build(
        pool.clone(),
        |media| media,
        Some(ws_media::Limits {
            lease_term_secs: long,
            ..ws_media::Limits::default()
        }),
    )
    .await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    let object_id = site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let due = START + long - long / 2 - RENEW_MARGIN_SECS;
    site.storage.lose(object_id);
    site.set_clock(due).await;
    let incomplete = RenewReport {
        incomplete: 1,
        ..RenewReport::default()
    };
    assert_eq!(site.renew().await, incomplete);
    let until = due + long;
    assert_eq!(site.lost(&id).await, vec![object_id]);
    drop(site);

    // The restart, with the shortest term. The object is still absent.
    let site = Site::start(pool).await;
    let mut now = due;
    for failures in 2..=4 {
        let (next, _) = site.schedule(&id).await.unwrap_or_default();
        assert!(next - now <= RENEW_RETRY_MAX_SECS);
        now = next;
        site.set_clock(now).await;
        assert_eq!(site.renew().await, incomplete);
        assert_eq!(site.schedule(&id).await.map(|s| s.1), Some(failures));
        assert!(now + TERM < until);
    }
    assert_eq!(site.storage.leases_for(ContentId::of(&envelope)).len(), 3);
    // The stored lease keeps the longer acknowledged retention.
    assert_eq!(site.lease(&id).await, Some((due, until, true)));

    // The creator uploads the bytes again.
    site.storage.put(&bytes);
    let (next, _) = site.schedule(&id).await.unwrap_or_default();
    site.set_clock(next).await;
    assert_eq!(site.renew().await, renewed(1));
    assert!(site.lost(&id).await.is_empty());
    let view = site.read(&id).await;
    let objects = &view.assert_status(StatusCode::OK)["objects"];
    assert_eq!(objects[0]["locations"][0]["base_url"], BASE_URL);
    assert_eq!(
        site.schedule(&id).await,
        Some((until - TERM / 2 - RENEW_MARGIN_SECS, 0))
    );
}

/// A read past the acknowledged retention withholds the location, and
/// stores the hub clock reading it acted on: with the system clock set
/// back afterwards, the object stays unconfirmed.
#[sqlx::test(migrations = false)]
async fn a_clock_set_back_never_restores_an_unconfirmed_location(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    site.set_system_time(START + TERM).await;
    let view = site.read(&id).await;
    let object = &view.assert_status(StatusCode::OK)["objects"][0];
    assert_eq!(object["unconfirmed"], true);
    assert_eq!(site.stored_clock().await, START + TERM);

    site.set_system_time(START + TERM - 100).await;
    let view = site.read(&id).await;
    let object = &view.assert_status(StatusCode::OK)["objects"][0];
    assert_eq!(object["unconfirmed"], true);
    assert_eq!(object["locations"], serde_json::json!([]));
}

/// The hub renews the most derived objects a derivation names together
/// with the original, which is more than one lease may list. The read
/// names those the provider lost, and no location once the lease ended.
#[sqlx::test(migrations = false)]
async fn a_manifest_with_more_objects_than_one_lease_lists_is_renewed_whole(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let segments: Vec<Item> = (0..MAX_DERIVED_OBJECTS)
        .map(|n| Item::segment(format!("segment {n}").as_bytes()))
        .collect();
    for n in 0..MAX_DERIVED_OBJECTS {
        site.storage.put(format!("segment {n}").as_bytes());
    }
    // What `store_derived` records: the stand-in for the provider takes no
    // upload.
    let ids: Vec<Vec<u8>> = segments.iter().map(|s| s.id.to_bytes().to_vec()).collect();
    sqlx::query("INSERT INTO media.derived_objects SELECT $1, unnest($2::bytea[])")
        .bind(&ContentId::of(&bytes).to_bytes()[..])
        .bind(ids)
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    ws_media::attach_derivation(
        &site.state,
        &ContentId::of(&envelope),
        &ContentId::of(&bytes),
        segments.iter().map(Item::entry).collect(),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));

    let last = segments.last().unwrap_or_else(|| panic!("none")).id;
    site.storage.lose(last);
    let now = START + TERM / 2;
    site.set_clock(now).await;
    assert_eq!(site.renew().await.incomplete, 1);
    for kept in [Item::of(&bytes)].iter().chain(&segments) {
        assert_eq!(site.storage.retain_until(kept.id), Some(now + TERM));
    }
    let read = site.read(&id).await;
    let derivation = &read.assert_status(StatusCode::OK)["derivations"][0];
    assert_eq!(derivation["lost"], serde_json::json!([last.to_text()]));
    assert_eq!(derivation["locations"][0]["base_url"], BASE_URL);

    site.set_clock(now + TERM).await;
    let read = site.read(&id).await;
    let derivation = &read.assert_status(StatusCode::OK)["derivations"][0];
    assert_eq!(derivation["locations"], serde_json::json!([]));
}
