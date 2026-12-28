//! The renewal pass over a backlog: leases that keep failing never hold
//! back the leases after them. The pass reads due leases in pages, and
//! these tests use a page of two leases, so that a full page of failures
//! comes before a healthy lease, as a full batch of [`store::RENEW_BATCH`]
//! failures would in production.

use axum::http::StatusCode;
use sqlx::PgPool;
use ws_protocol::ContentId;

use super::common::*;
use crate::env::Env;
use crate::hosted::HostedMedia;
use crate::store::{self, Due, RENEW_MARGIN_SECS, RENEW_RETRY_MIN_SECS, RenewReport};

async fn pass(site: &Site, batch: i64) -> RenewReport {
    let hosted = site
        .state
        .extension::<HostedMedia>()
        .unwrap_or_else(|| panic!("no hosted storage"));
    let directory = site
        .state
        .key_directory()
        .unwrap_or_else(|| panic!("no key directory"));
    store::renew_due(
        &site.pool,
        directory,
        hosted,
        None,
        Due::ByClock,
        batch,
        &Env::default(),
    )
    .await
    .unwrap_or_else(|err| panic!("{err:?}"))
}

/// Registers a manifest of one new object at the hub clock `at`.
async fn manifest_at(site: &Site, creator: &Creator, seed: u8, at: u64) -> (Vec<u8>, String) {
    site.set_clock(at).await;
    let bytes = object(seed, 10);
    site.storage.put(&bytes);
    let envelope = creator.manifest(&[&bytes]);
    site.register(creator, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let id = manifest_id(&envelope);
    (envelope, id)
}

#[sqlx::test(migrations = false)]
async fn a_full_page_of_failing_leases_does_not_starve_a_later_lease(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    // Two failing leases, due first, fill a page of two; the healthy lease
    // is due last.
    let (first, first_id) = manifest_at(&site, &quill, 1, START).await;
    let (second, second_id) = manifest_at(&site, &quill, 2, START + 1).await;
    let (_, healthy_id) = manifest_at(&site, &quill, 3, START + 2).await;
    site.storage.state().failing = vec![ContentId::of(&first), ContentId::of(&second)];

    let now = START + 2 + TERM - TERM / 2 - RENEW_MARGIN_SECS;
    site.set_clock(now).await;
    assert_eq!(
        pass(&site, 2).await,
        RenewReport {
            renewed: 1,
            failed: 2,
            ..RenewReport::default()
        }
    );
    assert_eq!(
        site.lease(&healthy_id).await.map(|lease| lease.0),
        Some(now)
    );
    // The failures are counted and wait a backoff, apart from their
    // retain until, which has not moved.
    for id in [&first_id, &second_id] {
        assert_eq!(
            site.schedule(id).await,
            Some((now + RENEW_RETRY_MIN_SECS, 1))
        );
    }
    assert_eq!(
        site.lease(&first_id).await,
        Some((START, START + TERM, true))
    );
    // Before the backoff ends, a pass tries nothing; after it, the
    // failures are tried again and back off further.
    assert_eq!(pass(&site, 2).await, RenewReport::default());
    site.set_clock(now + RENEW_RETRY_MIN_SECS).await;
    assert_eq!(
        pass(&site, 2).await,
        RenewReport {
            failed: 2,
            ..RenewReport::default()
        }
    );
    assert_eq!(
        site.schedule(&first_id).await,
        Some((now + 3 * RENEW_RETRY_MIN_SECS, 2))
    );
}

#[sqlx::test(migrations = false)]
async fn a_pass_reads_every_page_of_a_backlog(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let mut ids = Vec::new();
    for seed in 1..=5 {
        ids.push(manifest_at(&site, &quill, seed, START).await.1);
    }
    site.set_clock(START + TERM).await;
    assert_eq!(
        pass(&site, 2).await,
        RenewReport {
            renewed: 5,
            ..RenewReport::default()
        }
    );
    for id in &ids {
        assert_eq!(
            site.lease(id).await.map(|lease| lease.0),
            Some(START + TERM)
        );
    }
}
